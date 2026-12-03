//! Each Home widget in each of its shapes.
//!
//! - Square: a solid block with one big value.
//! - Wide: an emblem or ring on the left, details and chips on the right.
//! - Tall: a column with a list (Vault's items, Log time's days…).
//! - Large: a panel with a chart, cards or controls.
//!
//! The Tall and Large designs that came later (and Vault Wide) are in
//! [`super::cards_big`].

use super::super::{widgets::*, El};
use super::{
    grid::{caps, tile_style, TileLook},
    share_card::single_line,
    short_home_path,
};
use crate::{
    app::{App, Msg},
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, fill, rgb, Btn, Colors},
};
use iced::{
    alignment, mouse,
    widget::{canvas, column, container, row, slider, text, Column, Row, Space, Stack},
    Alignment, Color, Length, Point, Radians, Rectangle, Renderer, Theme,
};
use sauron::{
    home_layout::Shape,
    logtime::{DayStatus, WEEKDAY_LETTERS},
    vault,
};
use std::f32::consts::PI;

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
        if radius <= 0. {
            return Vec::new();
        }
        let stroke = |c: Color| {
            Stroke::default()
                .with_color(c)
                .with_width(self.width)
                .with_line_cap(stroke::LineCap::Round)
        };
        frame.stroke(&Path::circle(center, radius), stroke(self.track));
        let frac = self.frac.clamp(0., 1.);
        if frac > 0.001 {
            let arc = Path::new(|b| {
                b.arc(Arc {
                    center,
                    radius,
                    start_angle: Radians(-PI / 2.),
                    end_angle: Radians(-PI / 2. + 2. * PI * frac),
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

/// The rounded icon square in a widget's corner.
pub(super) fn badge<'a>(k: Colors, glyph: Icon, lit: bool, size: f32) -> El<'a> {
    container(icon(glyph, (size * 0.43) as u16).color(if lit { k.accent } else { k.text }))
        .width(size)
        .height(size)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .style(fill(
            if lit {
                alpha(k.accent, 0.16)
            } else if k.dark {
                rgb(0x3a3936)
            } else {
                rgb(0xf3efe5)
            },
            size * 0.28,
        ))
        .into()
}

pub(super) fn serif<'a>(s: impl ToString, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(size)
        .color(color)
        .font(crate::theme::serif_font())
        .wrapping(iced::widget::text::Wrapping::None)
}

/// A small rounded label with a dot.
pub(super) fn chip<'a>(k: Colors, s: impl ToString, color: Color) -> El<'a> {
    container(
        row![dot(color, 6.), label(s, 11, k.secondary)]
            .spacing(5)
            .align_y(Alignment::Center),
    )
    .padding([3, 8])
    .style(boxed(k.track, Color::TRANSPARENT, 0., 999.))
    .into()
}

/// The card around a widget's content.
pub(super) fn card<'a>(
    k: Colors,
    alert: bool,
    look: TileLook,
    pad: [u16; 2],
    body: impl Into<El<'a>>,
) -> El<'a> {
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(pad)
        .align_y(alignment::Vertical::Center)
        .style(tile_style(k, alert, look, 16.))
        .into()
}

impl App {
    /// Log time: today's time; Wide adds the week's bars; Large makes the
    /// week a chart.
    pub(super) fn logtime_card(
        &self,
        k: Colors,
        shape: Shape,
        w: f32,
        h: f32,
        look: TileLook,
    ) -> El<'_> {
        if shape == Shape::Tall {
            return self.logtime_tall(k, h, look);
        }
        let snap = &self.logtime.snap;
        let week = snap.week_for(self.c.week_start);
        let today = sauron::logtime::format_hm(snap.today_secs, true);
        let week_total = sauron::logtime::format_hm(week.total_secs, true);
        let locked = snap.currently_locked;
        let today_sub = row![
            dot(if locked { k.warning } else { k.accent }, 6.),
            label(
                if locked {
                    "Logged today · locked"
                } else {
                    "Logged today"
                },
                12,
                k.secondary
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        match shape {
            Shape::Wide => {
                let bars = self.week_bars(k, &week, (h - 70.).clamp(24., 48.), 12., 6.);
                card(
                    k,
                    false,
                    look,
                    [16, 20],
                    row![
                        column![
                            serif(today, 32., k.text),
                            today_sub,
                            Space::new().height(4),
                            label(format!("{week_total} this week"), 12, k.tertiary),
                        ]
                        .spacing(4),
                        fill_w(),
                        container(bars).align_y(alignment::Vertical::Bottom),
                    ]
                    .spacing(16)
                    .align_y(Alignment::Center),
                )
            }
            Shape::Large => {
                let bar_w = ((w - 40.) / 7. - 10.).clamp(12., 40.);
                let bars = self.week_bars(k, &week, (h - 190.).clamp(40., 220.), bar_w, 10.);
                let best = week
                    .slots
                    .iter()
                    .filter(|s| s.active_secs > 0)
                    .max_by_key(|s| s.active_secs);
                let best_line = match best {
                    Some(s) => format!(
                        "Best day {} · {}",
                        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][(s.weekday % 7) as usize],
                        sauron::logtime::format_hm(s.active_secs, true)
                    ),
                    None => "Nothing logged yet this week".to_string(),
                };
                card(
                    k,
                    false,
                    look,
                    [18, 20],
                    column![
                        row![
                            badge(k, Icon::Activity, false, 30.),
                            strong("Log time", 14, k.text),
                            fill_w(),
                            label("This week", 11, k.tertiary),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        row![
                            column![serif(today, 40., k.text), today_sub].spacing(4),
                            fill_w(),
                            column![
                                serif(week_total, 24., k.text),
                                label("This week", 12, k.secondary)
                            ]
                            .spacing(4)
                            .align_x(Alignment::End),
                        ]
                        .align_y(Alignment::End),
                        Space::new().height(Length::Fill),
                        container(bars)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        label(best_line, 11, k.tertiary),
                    ]
                    .spacing(10),
                )
            }
            _ => card(
                k,
                false,
                look,
                [14, 16],
                column![
                    row![
                        badge(k, Icon::Activity, false, 30.),
                        fill_w(),
                        dot(if locked { k.warning } else { k.accent }, 8.)
                    ]
                    .align_y(Alignment::Center),
                    Space::new().height(Length::Fill),
                    serif(today, 30., k.text),
                    label(
                        if locked {
                            "Today · locked"
                        } else {
                            "Logged today"
                        },
                        12,
                        k.secondary
                    ),
                ]
                .spacing(4),
            ),
        }
    }

    /// The week as bars, today in the accent.
    pub(super) fn week_bars(
        &self,
        k: Colors,
        week: &sauron::logtime::WeekView,
        max_h: f32,
        bar_w: f32,
        gap: f32,
    ) -> El<'_> {
        let most = week
            .slots
            .iter()
            .map(|s| s.active_secs)
            .max()
            .unwrap_or(0)
            .max(4 * 3600) as f32;
        let past = if k.dark { rgb(0x4a4742) } else { rgb(0xe5e0d4) };
        let untracked_fill = alpha(k.warning, if k.dark { 0.20 } else { 0.14 });
        let untracked_edge = alpha(k.warning, if k.dark { 0.58 } else { 0.48 });
        let untracked_text = alpha(k.warning, if k.dark { 0.88 } else { 0.82 });
        let mut cols = Row::new().spacing(gap).align_y(Alignment::End);
        for slot in &week.slots {
            let d = WEEKDAY_LETTERS[(slot.weekday % 7) as usize];
            let h = ((slot.active_secs as f32 / most) * max_h).clamp(8., max_h);
            let (bar, day): (El<'_>, El<'_>) = match slot.status {
                DayStatus::Today => (
                    container(Space::new().width(bar_w).height(h))
                        .style(fill(k.accent, 4.))
                        .into(),
                    strong(d, 10, k.accent).into(),
                ),
                DayStatus::Counted => (
                    container(Space::new().width(bar_w).height(if slot.active_secs == 0 {
                        7.
                    } else {
                        h
                    }))
                    .style(fill(past, 4.))
                    .into(),
                    label(d, 10, k.tertiary).into(),
                ),
                DayStatus::Untracked => (
                    container(Space::new().width(bar_w).height(10.))
                        .style(boxed(untracked_fill, untracked_edge, 1., 4.))
                        .into(),
                    label(d, 10, untracked_text).into(),
                ),
                DayStatus::Upcoming => (
                    container(Space::new().width(bar_w).height(5.))
                        .style(fill(k.track, 2.5))
                        .into(),
                    label(d, 10, k.tertiary).into(),
                ),
            };
            cols = cols.push(
                column![
                    bar,
                    container(day)
                        .width(bar_w)
                        .align_x(alignment::Horizontal::Center)
                ]
                .spacing(5)
                .align_x(Alignment::Center),
            );
        }
        cols.into()
    }

    /// Session: how the post is; Wide adds each area.
    pub(super) fn session_card(&self, k: Colors, shape: Shape, look: TileLook) -> El<'_> {
        match shape {
            Shape::Tall => return self.session_tall(k, look),
            Shape::Large => return self.session_large(k, look),
            _ => {}
        }
        let review: u32 = self.review.iter().sum();
        let alert = review > 0 || self.unseen > 0;
        let (state, color) = if alert {
            (format!("{} to review", review.max(1)), k.accent)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary)
        } else {
            ("All good".to_string(), k.success)
        };
        let tag = if !self.active() {
            "Paused".to_string()
        } else {
            match self.last_check.map(|at| at.elapsed().as_secs()) {
                Some(s) if s < 5 => "Just now".to_string(),
                Some(s) => format!("{s}s ago"),
                None => "Live".to_string(),
            }
        };
        let sub = if alert {
            "Click to see what happened"
        } else if !self.active() {
            "Monitoring paused"
        } else {
            "SSH, VNC, camera & screen"
        };
        if shape == Shape::Wide {
            let mut chips = Row::new().spacing(6);
            for (i, name) in ["Remote", "Actions", "Camera"].into_iter().enumerate() {
                let (_, c, _, _) = self.area_state(k, i);
                chips = chips.push(chip(k, name, c));
            }
            return card(
                k,
                alert,
                look,
                [14, 18],
                row![
                    badge(k, Icon::Shield, alert, 64.),
                    column![
                        row![
                            caps("Session", if alert { k.accent } else { k.success }),
                            fill_w(),
                            label(tag, 11, k.tertiary)
                        ]
                        .align_y(Alignment::Center),
                        serif(state, 22., k.text),
                        single_line(sub, 12, k.secondary),
                        Space::new().height(2),
                        container(chips).clip(true),
                    ]
                    .spacing(4),
                ]
                .spacing(16)
                .align_y(Alignment::Center),
            );
        }
        card(
            k,
            alert,
            look,
            [14, 16],
            column![
                row![
                    badge(k, Icon::Shield, alert, 30.),
                    fill_w(),
                    label(tag, 11, k.tertiary)
                ]
                .align_y(Alignment::Center),
                Space::new().height(Length::Fill),
                serif(state, 24., k.text),
                row![dot(color, 7.), single_line(sub, 11, k.tertiary)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            ]
            .spacing(4),
        )
    }

    /// Vault: whether things are locked; Tall lists each item.
    pub(super) fn vault_card(&self, k: Colors, shape: Shape, h: f32, look: TileLook) -> El<'_> {
        match shape {
            Shape::Wide => return self.vault_wide(k, look),
            Shape::Large => return self.vault_large(k, h, look),
            _ => {}
        }
        let managed_count = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        let managed = managed_count > 0;
        let open = self.open_dirs.len();
        let (state, color) = if let Some(l) = self.vault_open_label() {
            (l, k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let tag = if self.helper_ready {
            "gocryptfs"
        } else {
            "Set up"
        };
        let sub = if let Some(first) = self.open_dirs.iter().next() {
            let p = short_home_path(&self.p.home_dir, first, 22);
            if open > 1 {
                format!("{p} +{}", open - 1)
            } else {
                p
            }
        } else if managed {
            format!(
                "{managed_count} protected folder{}",
                if managed_count == 1 { "" } else { "s" }
            )
        } else {
            "Encrypt browsers & folders".to_string()
        };

        if shape == Shape::Tall {
            // Each protected browser and folder, open or locked.
            let (browsers, folders) = self.vault_lists();
            let mut items: Vec<(String, bool)> = browsers
                .iter()
                .filter(|(_, f, _, protected, _)| *protected && !f.is_empty())
                .map(|(b, f, ..)| {
                    (
                        browser_title(b).to_string(),
                        f.iter().any(|d| self.open_dirs.contains(d)),
                    )
                })
                .collect();
            items.extend(folders.iter().map(|(_, d)| {
                let name = d
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| d.display().to_string());
                (name, self.open_dirs.contains(d))
            }));
            let any_open = items.iter().any(|(_, o)| *o);
            let room =
                (((h - 150. - if any_open { 44. } else { 0. }) / 31.).floor() as usize).max(1);
            let mut list = Column::new().spacing(0);
            for (name, is_open) in items.iter().take(room) {
                list = list.push(
                    container(
                        row![
                            dot(if *is_open { k.warning } else { k.success }, 7.),
                            single_line(name, 13, k.text),
                            label(if *is_open { "Open" } else { "Locked" }, 11, k.tertiary),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .padding([7, 4]),
                );
            }
            if items.len() > room {
                list = list.push(
                    container(label(
                        format!("+{} more", items.len() - room),
                        11,
                        k.tertiary,
                    ))
                    .padding([6, 4]),
                );
            }
            if items.is_empty() {
                list = list.push(
                    container(label("Nothing protected yet", 12, k.tertiary)).padding([7, 4]),
                );
            }
            let head = container(
                column![
                    icon(Icon::Lock, 20).color(k.accent),
                    serif(state, 26., k.text),
                    single_line(sub, 12, k.secondary),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding([16, 16])
            .style(move |_: &Theme| container::Style {
                background: Some(alpha(k.accent, if k.dark { 0.12 } else { 0.08 }).into()),
                border: iced::Border {
                    radius: iced::border::Radius {
                        top_left: 15.,
                        top_right: 15.,
                        bottom_right: 0.,
                        bottom_left: 0.,
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
            let mut body = column![
                head,
                container(list).padding([8, 12]),
                Space::new().height(Length::Fill)
            ];
            if any_open {
                let action: Option<Msg> = (!look.editing).then_some(Msg::LockAll);
                body = body.push(
                    container(
                        btn(k, Btn::Push, Some(Icon::Lock), "Lock all", action).width(Length::Fill),
                    )
                    .padding(iced::Padding {
                        top: 0.,
                        right: 12.,
                        bottom: 12.,
                        left: 12.,
                    }),
                );
            }
            return container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .clip(true)
                .style(tile_style(k, false, look, 16.))
                .into();
        }
        card(
            k,
            false,
            look,
            [14, 16],
            column![
                row![
                    badge(k, Icon::Lock, false, 30.),
                    fill_w(),
                    label(tag, 11, k.tertiary)
                ]
                .align_y(Alignment::Center),
                Space::new().height(Length::Fill),
                serif(state, 22., k.text),
                row![dot(color, 7.), single_line(sub, 11, k.tertiary)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            ]
            .spacing(4),
        )
    }

    /// Eyes Comfort: the next break; Wide adds the screen coat's slider.
    pub(super) fn eyes_card(&self, k: Colors, shape: Shape, look: TileLook) -> El<'_> {
        match shape {
            Shape::Tall => return self.eyes_tall(k, look),
            Shape::Large => return self.eyes_large(k, look),
            _ => {}
        }
        let ec = &self.c.eye_comfort;
        let timer = &self.eyes.timer;
        let mins = timer.remaining_secs().div_ceil(60);
        let frac = if ec.reminder_enabled {
            1. - timer.progress()
        } else {
            0.
        };
        let ring_color = if ec.reminder_enabled {
            rgb(0xe8c27a)
        } else {
            k.tertiary
        };
        let coat = if ec.dim_enabled {
            format!("{} · {}% coat", ec.tint.label(), ec.effective_opacity_pct())
        } else {
            "Screen coat off".to_string()
        };
        if shape == Shape::Wide {
            let big: El<'_> = Stack::new()
                .push(ring(frac, ring_color, k, 84., 7.))
                .push(
                    container(serif(
                        if ec.reminder_enabled {
                            format!("{mins}m")
                        } else {
                            "Off".into()
                        },
                        20.,
                        k.text,
                    ))
                    .width(84)
                    .height(84)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center),
                )
                .into();
            let control: El<'_> = if look.editing {
                label(
                    if ec.dim_enabled {
                        format!("Coat {}%", ec.dim_level)
                    } else {
                        "Coat off".into()
                    },
                    11,
                    k.tertiary,
                )
                .into()
            } else {
                row![
                    slider(
                        0..=100,
                        if ec.dim_enabled { ec.dim_level } else { 0 },
                        Msg::EyeDimLevel
                    )
                    .width(Length::Fill)
                    .step(1u8),
                    label(
                        if ec.dim_enabled {
                            format!("{}%", ec.dim_level)
                        } else {
                            "Off".into()
                        },
                        11,
                        k.secondary
                    ),
                    switch(
                        k,
                        ec.dim_enabled,
                        16,
                        self.flip("eye_dim"),
                        Msg::EyeDimToggle
                    ),
                ]
                .spacing(10)
                .align_y(Alignment::Center)
                .into()
            };
            return card(
                k,
                false,
                look,
                [14, 18],
                row![
                    big,
                    column![
                        row![
                            caps("Eyes Comfort", rgb(0xe8c27a)),
                            fill_w(),
                            label(
                                if ec.reminder_enabled || ec.dim_enabled {
                                    "On"
                                } else {
                                    "Off"
                                },
                                11,
                                k.tertiary
                            )
                        ]
                        .align_y(Alignment::Center),
                        serif(
                            if ec.reminder_enabled {
                                format!("Break in {mins} min")
                            } else {
                                "Breaks off".to_string()
                            },
                            22.,
                            k.text
                        ),
                        single_line(coat, 12, k.secondary),
                        control,
                    ]
                    .spacing(5),
                ]
                .spacing(16)
                .align_y(Alignment::Center),
            );
        }
        let corner: El<'_> = if ec.reminder_enabled {
            ring(frac, ring_color, k, 26., 3.5)
        } else {
            dot(if ec.dim_enabled { k.accent } else { k.tertiary }, 8.)
        };
        let (big, small) = if ec.reminder_enabled {
            (format!("{mins}m"), "to the next break".to_string())
        } else if ec.dim_enabled {
            (
                format!("{}%", ec.effective_opacity_pct()),
                "screen coat".to_string(),
            )
        } else {
            ("Off".to_string(), "Dim & 20-20-20 breaks".to_string())
        };
        card(
            k,
            false,
            look,
            [14, 16],
            column![
                row![badge(k, Icon::Eye, ec.dim_enabled, 30.), fill_w(), corner]
                    .align_y(Alignment::Center),
                Space::new().height(Length::Fill),
                serif(big, 30., k.text),
                label(small, 12, k.secondary),
            ]
            .spacing(4),
        )
    }
}
