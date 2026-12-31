//! Each Home widget in each of its shapes.
//!
//! Every card opens with the same header ([`card_head`]): an icon tile, the
//! name, the status on the right, then the value in serif.
//!
//! - Square: the header, then one line at the bottom.
//! - Wide: the header with details and chips (Log time keeps its bars on
//!   the right).
//! - Tall: a column with a list (Vault's items, Log time's days…).
//! - Large: a panel with a chart, cards or controls.
//!
//! The Tall and Large designs that came later (and Vault Wide) are in
//! [`super::cards_big`].

use super::super::{widgets::*, El};
use super::grid::{tile_style, widget_icon, TileLook};
use crate::{
    app::{App, Msg},
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, opaque, row, text, Column, Row, Space},
    Alignment, Color, Length,
};
use sauron::{
    home_layout::{Shape, Widget},
    logtime::{DayStatus, WEEKDAY_LETTERS},
    vault,
};
use std::path::{Path, PathBuf};

/// The rounded icon square in a card's header.
fn badge<'a>(k: Colors, glyph: Icon, lit: bool, size: f32) -> El<'a> {
    container(icon(glyph, (size * 0.43) as u16).color(if lit { k.accent } else { k.text }))
        .width(size)
        .height(size)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .style(fill(
            if lit { alpha(k.accent, 0.16) } else { k.chip },
            size * 0.28,
        ))
        .into()
}

const TILE_PX: f32 = 26.;
/// The serif value under every card's header, the same size in every shape.
pub(super) const VALUE_PX: f32 = 26.;

/// A widget's name on its card: short, so it fits beside the status in a
/// Square (Customize keeps the full name).
fn card_name(widget: Widget) -> &'static str {
    match widget {
        Widget::Eyes => "Eyes",
        Widget::Focus => "Focus",
        _ => widget.name(),
    }
}

/// The one header every Home card opens with: a small icon tile, the
/// widget's name, its status on the right (and a control after it),
/// then the value in serif.
pub(super) fn card_head<'a>(
    k: Colors,
    widget: Widget,
    lit: bool,
    status: impl ToString,
    control: Option<El<'a>>,
    value: Option<String>,
) -> Column<'a, Msg> {
    // The name gives way (it clips) so the status always shows in full.
    let mut top = row![
        badge(k, widget_icon(widget), lit, TILE_PX),
        container(strong(card_name(widget), 13, k.text).wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        label(status, 11, k.tertiary).wrapping(text::Wrapping::None),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(c) = control {
        top = top.push(c);
    }
    let mut col = column![top].spacing(4).width(Length::Fill);
    if let Some(v) = value {
        col = col.push(one_line(
            v,
            VALUE_PX,
            k.text,
            Some(crate::theme::serif_font()),
        ));
    }
    col
}

/// Serif text kept on one line: a card's value.
pub(super) fn serif_line<'a>(s: impl ToString, size: f32, color: Color) -> iced::widget::Text<'a> {
    serif(s, size, color).wrapping(iced::widget::text::Wrapping::None)
}

/// Text kept on one line, ending in "…" when the card is too narrow.
pub(super) fn single_line<'a>(s: impl ToString, size: u16, color: Color) -> El<'a> {
    one_line(s, f32::from(size), color, None)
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
        // The header sits at the top in every card, short bodies included.
        .align_y(alignment::Vertical::Top)
        .clip(true)
        .style(tile_style(k, alert, look, 16.))
        .into()
}

/// A card's button that can be off. Off, it does nothing: on its own it
/// would let the press through to the card, which opens its page. In
/// Customize the press has to get there, as the whole card is held.
pub(super) fn own_press<'a>(look: TileLook, button: impl Into<El<'a>>) -> El<'a> {
    if look.editing {
        button.into()
    } else {
        opaque(button)
    }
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
        let hours = self.log_time_hours();
        let week = hours.week;
        let today = sauron::logtime::format_hm(hours.days[0], true);
        let week_total = sauron::logtime::format_hm(week.total_secs, true);
        let locked = snap.currently_locked;
        let today_sub = row![
            dot(
                if locked || snap.saving.losing() {
                    k.warning
                } else {
                    k.accent
                },
                6.
            ),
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

        let span_lower = if hours.extended_period() {
            "this period"
        } else {
            "this week"
        };
        let status = self.logtime_word();
        match shape {
            Shape::Wide => {
                let bars = self.week_bars(k, &week, (h - 70.).clamp(24., 48.), 12., 6.);
                card(
                    k,
                    false,
                    look,
                    [16, 20],
                    row![
                        card_head(k, Widget::LogTime, false, status, None, Some(today))
                            .push(label(format!("{week_total} {span_lower}"), 12, k.tertiary)),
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
                        card_head(k, Widget::LogTime, false, status, None, Some(today)).push(
                            row![
                                today_sub,
                                fill_w(),
                                label(format!("{week_total} {span_lower}"), 12, k.secondary),
                            ]
                            .align_y(Alignment::Center)
                        ),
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
                card_head(k, Widget::LogTime, false, status, None, Some(today))
                    .push(Space::new().height(Length::Fill))
                    .push(label(
                        if locked {
                            "Today · locked"
                        } else {
                            "Logged today"
                        },
                        12,
                        k.secondary,
                    )),
            ),
        }
    }

    /// Log time's state in a word, as its page tells it.
    pub(super) fn logtime_word(&self) -> &'static str {
        let snap = &self.logtime.snap;
        if snap.saving.losing() {
            "Not being saved"
        } else if snap.currently_locked {
            "Locked"
        } else if self.log_time_hours().imported[0] {
            "Synced"
        } else if snap.today_first_start.is_some() {
            "Counting"
        } else {
            "Waiting"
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
        let review = self.to_review();
        let alert = review > 0;
        let (state, color) = if alert {
            (format!("{} to review", review), k.accent)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary)
        } else if self.limited_coverage() {
            ("Some checks off".to_string(), k.warning)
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
        } else if self.limited_coverage() {
            "Some things may go unnoticed"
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
                card_head(k, Widget::Session, alert, tag, None, Some(state))
                    .push(container(chips).clip(true)),
            );
        }
        card(
            k,
            alert,
            look,
            [14, 16],
            card_head(k, Widget::Session, alert, tag, None, Some(state))
                .push(Space::new().height(Length::Fill))
                .push(
                    row![dot(color, 7.), single_line(sub, 11, k.tertiary)]
                        .spacing(6)
                        .align_y(Alignment::Center),
                ),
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
        let open = self.open_count();
        let (state, color) = if let Some(l) = self.vault_open_label() {
            (l, k.warning)
        } else if let Some(l) = self.vault_plain_label() {
            (l, k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let sub = if let Some(first) = self.open_dirs.iter().chain(&self.moved_open).next() {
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
            let word = |f: &[PathBuf]| {
                if f.iter().any(|d| self.shows_open(d)) {
                    "Open"
                } else if self.plain_in(f).is_some() {
                    "Not encrypted"
                } else {
                    "Locked"
                }
            };
            let mut items: Vec<(String, &str)> = browsers
                .iter()
                .filter(|(_, f, _, protected, _)| *protected && !f.is_empty())
                .map(|(b, f, ..)| (browser_title(b).to_string(), word(f)))
                .collect();
            items.extend(folders.iter().map(|(_, d)| {
                let name = d
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| d.display().to_string());
                (name, word(std::slice::from_ref(d)))
            }));
            let any_open = items.iter().any(|(_, s)| *s == "Open");
            let room =
                (((h - 150. - if any_open { 44. } else { 0. }) / 31.).floor() as usize).max(1);
            let mut list = Column::new().spacing(0);
            for (name, state) in items.iter().take(room) {
                list = list.push(
                    container(
                        row![
                            dot(
                                if *state == "Locked" {
                                    k.success
                                } else {
                                    k.warning
                                },
                                7.
                            ),
                            single_line(name, 13, k.text),
                            label(*state, 11, k.tertiary),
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
            let mut body = card_head(
                k,
                Widget::Vault,
                any_open,
                self.vault_tag(),
                None,
                Some(state),
            )
            .push(single_line(sub, 12, k.secondary))
            .push(container(list).padding([4, 0]))
            .push(Space::new().height(Length::Fill));
            if any_open {
                let action = (!look.editing && !self.busy).then_some(Msg::LockAll);
                body = body.push(own_press(
                    look,
                    btn_wide(k, Btn::Push, Some(Icon::Lock), "Lock all", action),
                ));
            }
            return card(k, false, look, [14, 16], body.height(Length::Fill));
        }
        card(
            k,
            false,
            look,
            [14, 16],
            card_head(
                k,
                Widget::Vault,
                open > 0,
                self.vault_tag(),
                None,
                Some(state),
            )
            .push(Space::new().height(Length::Fill))
            .push(
                row![dot(color, 7.), single_line(sub, 11, k.tertiary)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            ),
        )
    }

    /// The Vault's status on its card, the same in every shape.
    pub(super) fn vault_tag(&self) -> &'static str {
        if self.helper_ready {
            "gocryptfs"
        } else {
            "Set up"
        }
    }

    /// Eyes Comfort: quick screen-coat toggle + break countdown line across all sizes.
    pub(super) fn eyes_card(
        &self,
        k: Colors,
        shape: Shape,
        w: f32,
        h: f32,
        look: TileLook,
    ) -> El<'_> {
        match shape {
            Shape::Tall => return self.eyes_tall(k, w, h, look),
            Shape::Large => return self.eyes_large(k, w, h, look),
            _ => {}
        }
        let ec = &self.c.eye_comfort;
        let mins = self.eyes.timer.remaining_secs().div_ceil(60);
        // Wide has room for the whole phrase; Square, one column, doesn't.
        let break_line = if !ec.reminder_enabled {
            "Breaks off".to_string()
        } else if shape == Shape::Wide {
            format!("Break in {mins} min")
        } else {
            format!("Break {mins}m")
        };
        let coat_switch: El<'_> = if look.editing {
            dot(if ec.dim_enabled { k.accent } else { k.tertiary }, 8.)
        } else {
            switch(
                k,
                ec.dim_enabled,
                18,
                self.flip("eye_dim"),
                Msg::EyeDimToggle,
            )
        };
        if shape == Shape::Wide {
            // The % is in the header, so the coat's line names its tint.
            let control: El<'_> = if look.editing {
                label(format!("Screen coat · {}", ec.tint.label()), 11, k.tertiary).into()
            } else {
                row![
                    slide(
                        k,
                        if ec.dim_enabled { ec.dim_level } else { 0 },
                        Msg::EyeDimLevel
                    ),
                    label(ec.tint.label(), 11, k.secondary),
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
                card_head(
                    k,
                    Widget::Eyes,
                    ec.dim_enabled,
                    if ec.dim_enabled {
                        format!("{}%", ec.dim_level)
                    } else {
                        "Off".into()
                    },
                    Some(coat_switch),
                    Some(break_line),
                )
                .push(Space::new().height(Length::Fill))
                .push(control)
                .height(Length::Fill),
            );
        }
        card(
            k,
            false,
            look,
            [14, 16],
            card_head(
                k,
                Widget::Eyes,
                ec.dim_enabled,
                if ec.dim_enabled {
                    format!("{}%", ec.dim_level)
                } else {
                    "Off".into()
                },
                Some(coat_switch),
                Some(break_line),
            )
            .push(Space::new().height(Length::Fill))
            // What the % in the header is.
            .push(single_line(
                if ec.dim_enabled {
                    format!("Screen coat · {}", ec.tint.label())
                } else {
                    "Screen coat".into()
                },
                12,
                k.secondary,
            )),
        )
    }
}

/// `dir` as `~/...` when it is inside `home` (`~` for `home` itself),
/// cut to `max_chars`.
fn short_home_path(home: &Path, dir: &Path, max_chars: usize) -> String {
    let pretty = if let Ok(rel) = dir.strip_prefix(home) {
        if rel.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rel.display())
        }
    } else {
        dir.display().to_string()
    };
    truncate_tail(&pretty, max_chars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        advanced::{
            clipboard,
            layout::{Layout, Limits},
            widget::Tree,
            Shell,
        },
        mouse, Event, Point, Rectangle, Size,
    };

    /// Whether a press on a button that's off stops there, rather than going
    /// on to the card under it.
    fn stops(editing: bool) -> bool {
        let look = TileLook {
            editing,
            ..TileLook::default()
        };
        let k = Colors::new(sauron::config::ThemeMode::Dark);
        let mut button = own_press(look, btn(k, Btn::Push, None, "Lock all", None));
        let pen = crate::glass_card::tests::renderer();
        let mut tree = Tree::new(&button);
        let room = Limits::new(Size::ZERO, Size::new(300., 100.));
        let node = button.as_widget_mut().layout(&mut tree, &pen, &room);
        let mut said = Vec::new();
        let mut shell = Shell::new(&mut said);
        button.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Layout::new(&node),
            mouse::Cursor::Available(Point::new(20., 10.)),
            &pen,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(Size::new(300., 100.)),
        );
        let stopped = shell.is_event_captured();
        assert!(said.is_empty());
        stopped
    }

    #[test]
    fn a_button_that_is_off_keeps_the_press_but_not_in_customize() {
        assert!(stops(false), "the card's page would open");
        assert!(!stops(true), "the widget couldn't be picked up by it");
    }
}
