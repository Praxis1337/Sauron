//! Home, Monitor, Log time, and Session status sheet views.
//!
//! - [`share_card`]: animated, stationary Share tile on Home.
//! - [`share_canvas`]: 60fps canvas renderers for the Home Share tile.

mod share_canvas;
mod share_card;

use super::{widgets::*, El};
use crate::{
    app::{glass, App, Msg, Switch},
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, pad, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, slider, text, Column, Row, Space},
    Alignment, Color, Element, Length,
};
use sauron::{
    cli::Tab,
    logtime::{DayStatus, WEEKDAY_LETTERS},
    vault,
};
use share_card::{single_line, HOME_TILE_HEIGHT};
use std::path::Path;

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

impl App {
    /// An area's state for its button and popup: words, dot colour,
    /// whether it needs a look, and whether its checks are on.
    pub(in crate::app::view) fn area_state(
        &self,
        k: Colors,
        area: usize,
    ) -> (String, Color, bool, bool) {
        let c = &self.c;
        let on = c.monitoring
            && match area {
                0 => c.watch_vnc || c.watch_ssh || c.watch_tools || c.watch_sessions,
                1 => c.watch_processes,
                _ => c.device_alerts || c.screenshot_alerts,
            };
        let n = self.review[area];
        if n > 0 {
            return (format!("{n} to review"), k.accent, true, on);
        }
        if !c.monitoring {
            return ("Paused".into(), k.tertiary, false, on);
        }
        if !on {
            return ("Off".into(), k.tertiary, false, on);
        }
        if area == 2 && (self.camera_in_use || self.microphone_in_use) {
            let what = match (self.camera_in_use, self.microphone_in_use) {
                (true, true) => "Camera and mic in use",
                (true, false) => "Camera in use",
                _ => "Microphone in use",
            };
            return (what.into(), k.warning, false, on);
        }
        let calm = match area {
            0 => "No one is connected",
            1 => "Nothing unusual",
            _ => "Not in use",
        };
        (calm.into(), k.success, false, on)
    }

    /// Monitor: how each area is, as four big buttons that open their status
    /// popup, and the everyday actions. The details stay in the log.
    pub(in crate::app::view) fn monitor(&self, k: Colors) -> El<'_> {
        let to_review: u32 = self.review.iter().sum();
        let (heading, sub) = if !self.active() {
            (
                "Checks are paused.".to_string(),
                "Resume them to hear about anything unusual.",
            )
        } else if self.unseen > 0 {
            let n = to_review.max(1);
            (
                if n == 1 {
                    "One thing to review.".to_string()
                } else {
                    format!("{n} things to review.")
                },
                "Open an area to see how it is.",
            )
        } else {
            (
                "Your post is quiet.".to_string(),
                "Nothing unusual right now.",
            )
        };
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let open = self.open_dirs.len();
        let files = if let Some(label) = self.vault_open_label() {
            (label, k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Nothing protected yet".to_string(), k.tertiary)
        };
        let card = |glyph: Icon,
                    name: &'static str,
                    state: String,
                    color: Color,
                    alert: bool,
                    msg: Msg|
         -> El<'_> {
            let glyph_box = container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ));
            button(
                row![
                    glyph_box,
                    column![
                        strong(name, 14, k.text),
                        row![dot(color, 7.), label(state, 12, k.secondary)]
                            .spacing(7)
                            .align_y(Alignment::Center),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    icon(Icon::ChevronRight, 14).color(k.tertiary),
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(18)
            .on_press(msg)
            .style(button_paint(k, Btn::Tile(alert)))
            .into()
        };
        let area = |i: usize, glyph: Icon, name: &'static str| -> El<'_> {
            let (state, color, alert, _) = self.area_state(k, i);
            card(glyph, name, state, color, alert, Msg::Status(Some(i)))
        };
        let cards = vec![
            area(0, Icon::Desktop, "Remote access"),
            area(1, Icon::AlertTriangle, "Suspicious actions"),
            area(2, Icon::Eye, "Camera & screen"),
            card(
                Icon::Lock,
                "Your files",
                files.0,
                files.1,
                false,
                Msg::Tab(Tab::Vault),
            ),
        ];
        // Two columns, or one when the window is narrow.
        let per_row = if self.content_width() < 600. { 1 } else { 2 };
        let grid = grid_of(cards, per_row);
        let mut actions = Row::new().spacing(10);
        if self.unseen > 0 {
            actions = actions.push(btn(
                k,
                Btn::Primary,
                Some(Icon::Check),
                "Mark as seen",
                Some(Msg::Ack),
            ));
        }
        actions = actions
            .push(btn(
                k,
                if self.unseen > 0 {
                    Btn::Push
                } else {
                    Btn::Primary
                },
                Some(Icon::Lock),
                "Lock everything",
                (open > 0 && !self.busy).then_some(Msg::LockAll),
            ))
            .push(if self.c.monitoring {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Pause),
                    "Pause checks",
                    Some(Msg::Toggle(Switch::Monitoring, false)),
                )
            } else {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Play),
                    "Resume checks",
                    Some(Msg::Toggle(Switch::Monitoring, true)),
                )
            })
            .push(btn(
                k,
                Btn::Push,
                Some(Icon::List),
                "Audit log",
                Some(Msg::OpenAuditLog),
            ));
        let checked = match self.last_check.map(|t| t.elapsed().as_secs()) {
            Some(s) if s < 5 => "Last checked just now".to_string(),
            Some(s) => format!("Last checked {s}s ago"),
            None => String::new(),
        };
        column![
            text(heading)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(grid).padding(pad(30., 0., 0., 0.)),
            container(actions).padding(pad(20., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            label(checked, 12, k.tertiary),
        ]
        .max_width(760)
        .height(Length::Fill)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Home: a greeting, live log time summary, and the tools of this post.
    pub(in crate::app::view) fn home(&self, k: Colors) -> El<'_> {
        use chrono::Timelike;
        let now_local = chrono::Local::now();
        let greeting = match now_local.hour() {
            5..=11 => "Good morning.",
            12..=17 => "Good afternoon.",
            _ => "Good evening.",
        };
        let sub = if self.unseen > 0 {
            "Something on your session needs a look."
        } else {
            "Here's your post today."
        };
        let snap = &self.logtime.snap;
        let week = snap.week_for(self.c.week_start);
        let today_str = sauron::logtime::format_hm(snap.today_secs, true);
        let week_str = sauron::logtime::format_hm(week.total_secs, true);
        let today_sub: El<'_> = if snap.currently_locked {
            row![
                dot(k.warning, 6.),
                label("Logged today · locked", 12, k.secondary)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        } else {
            row![dot(k.accent, 6.), label("Logged today", 12, k.secondary)]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
        };
        let today_col: El<'_> = column![
            text(today_str)
                .size(40.)
                .color(k.text)
                .font(crate::theme::serif_font()),
            today_sub,
        ]
        .spacing(4)
        .into();
        let week_col: El<'_> = column![
            text(week_str)
                .size(26.)
                .color(k.text)
                .font(crate::theme::serif_font()),
            label("This week", 12, k.secondary),
        ]
        .spacing(4)
        .into();

        let max_week = week
            .slots
            .iter()
            .map(|s| s.active_secs)
            .max()
            .unwrap_or(0)
            .max(4 * 3600) as f32;
        let past_bar = if k.dark { rgb(0x4a4742) } else { rgb(0xe5e0d4) };
        let untracked_fill = alpha(k.warning, if k.dark { 0.20 } else { 0.14 });
        let untracked_edge = alpha(k.warning, if k.dark { 0.58 } else { 0.48 });
        let untracked_text = alpha(k.warning, if k.dark { 0.88 } else { 0.82 });
        let mut bars = Row::new().spacing(7).align_y(Alignment::End);
        let mut days = Row::new().spacing(7);
        for slot in &week.slots {
            let d = WEEKDAY_LETTERS[(slot.weekday % 7) as usize];
            let prop_h = ((slot.active_secs as f32 / max_week) * 42.).clamp(10., 42.);
            let (bar_el, day_el): (El<'_>, El<'_>) = match slot.status {
                DayStatus::Today => {
                    let h = if slot.active_secs == 0 { 8. } else { prop_h };
                    (
                        container(Space::new().width(16).height(h))
                            .style(fill(k.accent, 4.))
                            .into(),
                        strong(d, 10, k.accent).into(),
                    )
                }
                DayStatus::Counted => {
                    let h = if slot.active_secs == 0 { 7. } else { prop_h };
                    (
                        container(Space::new().width(16).height(h))
                            .style(fill(past_bar, 4.))
                            .into(),
                        label(d, 10, k.tertiary).into(),
                    )
                }
                DayStatus::Untracked => (
                    container(Space::new().width(16).height(10.))
                        .style(boxed(untracked_fill, untracked_edge, 1., 4.))
                        .into(),
                    label(d, 10, untracked_text).into(),
                ),
                DayStatus::Upcoming => (
                    container(Space::new().width(16).height(5.))
                        .style(fill(k.track, 2.5))
                        .into(),
                    label(d, 10, k.tertiary).into(),
                ),
            };
            bars = bars.push(bar_el);
            days = days.push(
                container(day_el)
                    .width(16)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let log_card = button(
            row![
                today_col,
                container(Space::new().width(1).height(44)).style(fill(k.separator, 0.)),
                week_col,
                fill_w(),
                if self.content_width() < 600. {
                    Element::from(Space::new())
                } else {
                    container(column![bars, days].spacing(6))
                        .align_y(alignment::Vertical::Bottom)
                        .into()
                },
            ]
            .spacing(24)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([20, 24])
        .on_press(Msg::Tab(Tab::LogTime))
        .style(button_paint(k, Btn::Tile(false)));

        let t = self.t();
        let managed_count = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        let managed = managed_count > 0;
        let open = self.open_dirs.len();
        let vault_state = if let Some(label) = self.vault_open_label() {
            (label, k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let vault_tag = if self.helper_ready {
            "gocryptfs"
        } else {
            "Set up"
        };
        let vault_sub = if let Some(first_open) = self.open_dirs.iter().next() {
            let p = short_home_path(&self.p.home_dir, first_open, 22);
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

        let review: u32 = self.review.iter().sum();
        let session_state = if review > 0 || self.unseen > 0 {
            (format!("{} to review", review.max(1)), k.accent, true)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary, false)
        } else {
            ("All good".to_string(), k.success, false)
        };
        let session_tag = if !self.active() {
            "Paused".to_string()
        } else {
            match self.last_check.map(|at| at.elapsed().as_secs()) {
                Some(s) if s < 5 => "Just now".to_string(),
                Some(s) => format!("{s}s ago"),
                None => "Live".to_string(),
            }
        };
        let session_sub = if review > 0 || self.unseen > 0 {
            "Click to inspect alerts"
        } else if !self.active() {
            "Monitoring paused"
        } else {
            "SSH, VNC, camera & screen"
        };

        let static_tool = |glyph: Icon,
                           name: &'static str,
                           top_tag: String,
                           state: String,
                           sub_line: String,
                           color: Color,
                           alert: bool,
                           msg: Msg|
         -> El<'_> {
            let badge = container(icon(glyph, 17).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    11.,
                ));
            let top =
                row![badge, fill_w(), label(top_tag, 11, k.tertiary)].align_y(Alignment::Center);
            let status_row = row![dot(color, 7.), single_line(state, 12, k.secondary)]
                .spacing(6)
                .align_y(Alignment::Center);
            let body = column![
                top,
                Space::new().height(Length::Fill),
                column![
                    strong(name, 14, k.text),
                    status_row,
                    single_line(sub_line, 11, k.tertiary),
                ]
                .spacing(3),
                Space::new().height(7),
                Space::new().height(4),
            ]
            .height(Length::Fill);
            button(body)
                .width(Length::Fill)
                .height(HOME_TILE_HEIGHT)
                .padding(16)
                .on_press(msg)
                .style(button_paint(k, Btn::Tile(alert)))
                .into()
        };

        let share_card = self.home_share_card(k, t);

        let tools = vec![
            static_tool(
                Icon::Lock,
                "Vault",
                vault_tag.to_string(),
                vault_state.0,
                vault_sub,
                vault_state.1,
                false,
                Msg::Tab(Tab::Vault),
            ),
            share_card,
            static_tool(
                Icon::Shield,
                "Session",
                session_tag,
                session_state.0,
                session_sub.to_string(),
                session_state.1,
                session_state.2,
                Msg::Status(None),
            ),
        ];
        // Three across whenever they fit (every width the window allows): a
        // two-across grid would leave the third alone on a row that a short
        // window can't show.
        let per_row = if self.content_width() < 520. { 1 } else { 3 };
        let tools = grid_of(tools, per_row);
        // Eyes Comfort quick strip: live dimming slider right on Home + jump to Eyes page.
        let ec = &self.c.eye_comfort;
        let eye_sub = if ec.reminder_enabled {
            let mins = (self.eyes.timer.remaining_secs() + 59) / 60;
            if ec.dim_enabled {
                format!("{} · Break in {mins}m", ec.tint.label())
            } else {
                format!("Off · Break in {mins}m")
            }
        } else if ec.dim_enabled {
            format!("{} · {}% coat", ec.tint.label(), ec.effective_opacity_pct())
        } else {
            "Dim screen & 20-20-20 breaks".to_string()
        };
        let eye_badge =
            container(icon(Icon::Eye, 16).color(if ec.dim_enabled { k.accent } else { k.text }))
                .width(34)
                .height(34)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if ec.dim_enabled {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    10.,
                ));
        let eye_link = button(
            row![
                eye_badge,
                column![
                    strong("Eyes Comfort", 13, k.text),
                    label(eye_sub, 11, k.tertiary)
                ]
                .spacing(2),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([2, 6])
        .on_press(Msg::Tab(Tab::Eyes))
        .style(button_paint(k, Btn::Plain));
        let eye_strip = container(
            row![
                eye_link,
                Space::new().width(8),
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
                    k.secondary,
                ),
                switch(
                    k,
                    ec.dim_enabled,
                    16,
                    self.flip("eye_dim"),
                    Msg::EyeDimToggle
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([12, 16])
        .style(boxed(k.group, k.separator, 1., 14.));

        // A short window gets tighter spacing, so the cards stay in view.
        let short = self.window_size.height < 640.;
        let (top, gap) = if short { (12., 16.) } else { (28., 28.) };
        column![
            text(greeting)
                .size(if short { 34 } else { 40 })
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(4., 0., 0., 1.)),
            container(log_card).padding(pad(gap, 0., 0., 0.)),
            container(tools).padding(pad(if short { 10. } else { 14. }, 0., 0., 0.)),
            container(eye_strip).padding(pad(if short { 10. } else { 14. }, 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(top, 20., 8., 20.))
        .into()
    }

    /// The status popup: one area in detail, or the three areas to pick from.
    pub(in crate::app::view) fn status_sheet(&self, k: Colors, area: Option<usize>) -> El<'_> {
        const AREAS: [(Icon, &str, &str); 3] = [
            (
                Icon::Desktop,
                "Remote access",
                "Someone reaching your session from another computer",
            ),
            (
                Icon::AlertTriangle,
                "Suspicious actions",
                "Programs doing things you didn't ask for",
            ),
            (
                Icon::Eye,
                "Camera & screen",
                "Your camera, microphone or screen being used",
            ),
        ];
        let close = button(icon(Icon::X, 14).color(k.tertiary))
            .padding(8)
            .on_press(Msg::Close)
            .style(button_paint(k, Btn::Plain));
        let glyph_box = |glyph: Icon, alert: bool| -> El<'_> {
            container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ))
                .into()
        };
        let Some(area) = area else {
            // All three areas, each opening its own popup.
            let mut rows = Column::new().spacing(8);
            for (i, (glyph, name, _)) in AREAS.into_iter().enumerate() {
                let (state, color, alert, _) = self.area_state(k, i);
                rows = rows.push(
                    button(
                        row![
                            glyph_box(glyph, alert),
                            column![
                                strong(name, 14, k.text),
                                row![dot(color, 7.), label(state, 12, k.secondary)]
                                    .spacing(7)
                                    .align_y(Alignment::Center),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            icon(Icon::ChevronRight, 14).color(k.tertiary),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .on_press(Msg::Status(Some(i)))
                    .style(button_paint(k, Btn::Tile(alert))),
                );
            }
            let mut note = Column::new();
            if self.limited_coverage() {
                note = note.push(
                    container(label(
                        "Some checks can't run on this post, so a few things may go unnoticed.",
                        12,
                        k.warning,
                    ))
                    .padding(pad(12., 0., 0., 0.)),
                );
            }
            return column![
                row![
                    column![
                        strong("Your session", 15, k.text),
                        label("What Sauron keeps an eye on for you.", 12, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    close,
                ]
                .align_y(Alignment::Center),
                container(rows).padding(pad(16., 0., 0., 0.)),
                note,
            ]
            .into();
        };
        let area = area.min(2);
        let (glyph, name, about) = AREAS[area];
        let (state, color, alert, on) = self.area_state(k, area);
        let stats = self.areas[area];
        let today = stats.today();
        let last = stats.last().map(|t| {
            if t.date_naive() == chrono::Local::now().date_naive() {
                t.format("%H:%M").to_string()
            } else {
                t.format("%-d %b").to_string()
            }
        });
        let context = if alert {
            format!("Last at {}.", last.clone().unwrap_or_default())
        } else if !self.c.monitoring {
            "Checks are paused. Turn them back on in Settings.".to_string()
        } else if !on {
            "This check is turned off.".to_string()
        } else {
            "Checked just now. You'll get an alert the moment that changes.".to_string()
        };
        let fact = |name: &'static str, value: String| -> El<'_> {
            container(column![label(name, 11, k.tertiary), strong(value, 14, k.text)].spacing(3))
                .width(Length::Fill)
                .padding([10, 12])
                .style(glass::card(k, 12., None))
                .into()
        };
        let facts = row![
            fact(
                "Today",
                match today {
                    0 => "Nothing".to_string(),
                    1 => "1 time".to_string(),
                    n => format!("{n} times"),
                }
            ),
            fact("Last time", last.unwrap_or_else(|| "Never".into())),
            fact(
                "Checks",
                if !self.c.monitoring {
                    "Paused"
                } else if on {
                    "On"
                } else {
                    "Off"
                }
                .to_string()
            ),
        ]
        .spacing(8);
        let settings_link = button(
            row![
                label("Settings", 13, k.accent),
                icon(Icon::ChevronRight, 12).color(k.accent)
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([8, 4])
        .on_press(Msg::StatusSettings)
        .style(button_paint(k, Btn::Plain));
        let lock = btn(
            k,
            Btn::Push,
            Some(Icon::Lock),
            "Lock everything",
            (!self.open_dirs.is_empty() && !self.busy).then_some(Msg::LockAll),
        );
        let buttons = if alert {
            row![
                btn(k, Btn::Primary, None, "Mark as seen", Some(Msg::Ack)),
                lock,
                fill_w(),
                settings_link
            ]
        } else {
            row![
                btn(k, Btn::Push, None, "Close", Some(Msg::Close)),
                fill_w(),
                settings_link
            ]
        }
        .spacing(8)
        .align_y(Alignment::Center);
        column![
            row![
                glyph_box(glyph, alert),
                column![strong(name, 15, k.text), label(about, 12, k.secondary)]
                    .spacing(2)
                    .width(Length::Fill),
                close,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            container(
                row![
                    dot(color, 10.),
                    text(state)
                        .size(28)
                        .color(k.text)
                        .font(crate::theme::serif_font())
                ]
                .spacing(10)
                .align_y(Alignment::Center)
            )
            .padding(pad(18., 0., 0., 0.)),
            container(label(context, 13, k.secondary)).padding(pad(4., 0., 0., 0.)),
            container(facts).padding(pad(18., 0., 0., 0.)),
            container(buttons).padding(pad(20., 0., 0., 0.)),
        ]
        .into()
    }
}
