#![allow(unused_imports)]
use super::super::{
    glass, halo, qr, story, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun, PhoneStep,
    Setup, Switch, UnlockHow, VaultPick,
};
use super::{
    widgets::*, Detector, El, BAR, INSPECTOR, INSPECTOR_NARROW, MAX_CONTENT, SETTINGS_NAV, SIDEBAR,
    SIDEBAR_COMPACT,
};
use crate::{
    icons::{icon, Icon},
    layers::Layers,
    theme::{
        alpha, bar_paint, boxed, button_paint, entry_paint, fill, pad, rail, rgb, ui_font, Btn,
        Colors,
    },
};
use beaucold::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    vault::{self, Mode},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, mouse_area, progress_bar, row, scrollable, text,
        text_input, Column, Row, Space,
    },
    Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme,
};
use std::{path::Path, path::PathBuf, time::Instant};

impl App {
    // ------------------------------------------------------------------- Home

    /// An area's state for its button and popup: words, dot colour,
    /// whether it needs a look, and whether its checks are on.
    pub(super) fn area_state(&self, k: Colors, area: usize) -> (String, Color, bool, bool) {
        let c = &self.c;
        let on = c.monitoring
            && match area {
                0 => c.watch_vnc || c.watch_rdp || c.watch_ssh || c.watch_tools || c.watch_sessions,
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
    pub(super) fn monitor(&self, k: Colors) -> El<'_> {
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
        let files = if open > 0 {
            (format!("{open} open"), k.warning)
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
            });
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

    /// Home: a greeting, log time (planned), and the tools of this post.
    pub(super) fn home(&self, k: Colors) -> El<'_> {
        use chrono::Timelike;
        let greeting = match chrono::Local::now().hour() {
            5..=11 => "Good morning.",
            12..=17 => "Good afternoon.",
            _ => "Good evening.",
        };
        let sub = if self.unseen > 0 {
            "Something on your session needs a look."
        } else {
            "Here's your post today."
        };
        // Log time: planned, so its card shows the layout without numbers.
        let figure = |value: &'static str, name: &'static str, size: f32| -> El<'_> {
            column![
                text(value)
                    .size(size)
                    .color(k.tertiary)
                    .font(crate::theme::serif_font()),
                label(name, 12, k.tertiary),
            ]
            .spacing(4)
            .into()
        };
        let mut bars = Row::new().spacing(7).align_y(Alignment::End);
        let mut days = Row::new().spacing(7);
        for d in ["M", "T", "W", "T", "F", "S", "S"] {
            bars = bars.push(container(Space::new().width(16).height(6)).style(fill(k.track, 4.)));
            days = days.push(
                container(label(d, 10, k.tertiary))
                    .width(16)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let log_card = button(
            row![
                figure("–h –m", "Logged today", 40.),
                container(Space::new().width(1).height(44)).style(fill(k.separator, 0.)),
                figure("–h –m", "This week", 26.),
                fill_w(),
                column![
                    container(strong("Soon", 10, k.accent))
                        .padding([2, 7])
                        .style(fill(alpha(k.accent, 0.14), 999.)),
                    if self.content_width() < 600. {
                        Element::from(Space::new())
                    } else {
                        container(column![bars, days].spacing(6))
                            .padding(pad(8., 0., 0., 0.))
                            .into()
                    },
                ]
                .align_x(Alignment::End),
            ]
            .spacing(24)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([20, 24])
        .on_press(Msg::Tab(Tab::LogTime))
        .style(button_paint(k, Btn::Tile(false)));

        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let open = self.open_dirs.len();
        let vault_state = if open > 0 {
            (format!("{open} open"), k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let review: u32 = self.review.iter().sum();
        let session_state = if review > 0 || self.unseen > 0 {
            (format!("{} to review", review.max(1)), k.accent, true)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary, false)
        } else {
            ("All good".to_string(), k.success, false)
        };
        let tool = |glyph: Icon,
                    name: &'static str,
                    state: String,
                    color: Option<Color>,
                    alert: bool,
                    msg: Msg|
         -> El<'_> {
            let badge = container(icon(glyph, 17).color(if alert { k.accent } else { k.text }))
                .width(36)
                .height(36)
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
            let mut line = Row::new().spacing(6).align_y(Alignment::Center);
            if let Some(c) = color {
                line = line.push(dot(c, 7.));
            }
            line = line.push(label(state, 12, k.secondary));
            button(column![badge, column![strong(name, 14, k.text), line].spacing(3)].spacing(12))
                .width(Length::Fill)
                .padding(16)
                .on_press(msg)
                .style(button_paint(k, Btn::Tile(alert)))
                .into()
        };
        let tools = vec![
            tool(
                Icon::Lock,
                "Vault",
                vault_state.0,
                Some(vault_state.1),
                false,
                Msg::Tab(Tab::Vault),
            ),
            tool(
                Icon::Download,
                "Share",
                "Coming soon".into(),
                None,
                false,
                Msg::Tab(Tab::Share),
            ),
            tool(
                Icon::Shield,
                "Session",
                session_state.0,
                Some(session_state.1),
                session_state.2,
                Msg::Status(None),
            ),
        ];
        let per_row = if self.content_width() < 520. {
            1
        } else if self.content_width() < 680. {
            2
        } else {
            3
        };
        let tools = grid_of(tools, per_row);
        column![
            text(greeting)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(log_card).padding(pad(28., 0., 0., 0.)),
            container(tools).padding(pad(14., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Log time: planned. The page shows what it will hold, without numbers.
    pub(super) fn log_time(&self, k: Colors) -> El<'_> {
        let soon = row![
            container(icon(Icon::Activity, 20).color(k.accent))
                .width(44)
                .height(44)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(k.accent, 0.14), 12.)),
            column![
                strong("Coming in a future version", 15, k.text),
                label(
                    "BeauCold will count the time your session is in use on this post, without the time it's locked.",
                    12,
                    k.secondary
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let stat = |name: &'static str| -> El<'_> {
            glass::panel(
                k,
                16.,
                None,
                container(
                    column![
                        text("–h –m")
                            .size(30)
                            .color(k.tertiary)
                            .font(crate::theme::serif_font()),
                        label(name, 12, k.tertiary),
                    ]
                    .spacing(6),
                )
                .padding([16, 18])
                .width(Length::Fill),
            )
        };
        let mut week = Row::new().spacing(14).align_y(Alignment::End);
        for d in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
            week = week.push(
                column![
                    container(Space::new().width(Length::Fill).height(6)).style(fill(k.track, 5.)),
                    label(d, 11, k.tertiary),
                ]
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fill),
            );
        }
        let week_card = glass::panel(
            k,
            16.,
            None,
            container(column![
                caption(k, "This week"),
                container(week).padding(pad(40., 0., 0., 0.))
            ])
            .padding([16, 18])
            .width(Length::Fill),
        );
        column![
            text("Log time.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Time your session was in use. Locked time doesn't count.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(soon).padding([20, 22])
            ))
            .padding(pad(26., 0., 0., 0.)),
            container(row![stat("Today"), stat("This week"), stat("This month")].spacing(12))
                .padding(pad(12., 0., 0., 0.)),
            container(week_card).padding(pad(12., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// The status popup: one area in detail, or the three areas to pick from.
    pub(super) fn status_sheet(&self, k: Colors, area: Option<usize>) -> El<'_> {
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
                        label("What BeauCold keeps an eye on for you.", 12, k.secondary),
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

    /// Sharing files with other posts over the cluster's network: planned,
    /// so this page says what it will do.
    pub(super) fn share(&self, k: Colors) -> El<'_> {
        let soon = row![
            container(icon(Icon::Download, 20).color(k.accent))
                .width(44)
                .height(44)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(k.accent, 0.14), 12.)),
            column![
                strong("Coming in a future version", 15, k.text),
                label(
                    "Drop files or folders, pick a post, and they go straight there at local network speed.",
                    12,
                    k.secondary
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
            btn(k, Btn::Primary, None, "Choose files…", None),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let point = |title: &'static str, detail: &'static str| -> El<'_> {
            row![
                dot(k.accent, 7.),
                column![strong(title, 13, k.text), label(detail, 12, k.secondary)].spacing(2),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let plan = column![
            point(
                "Fast",
                "Files go post to post over the cluster's network, not the internet."
            ),
            point("Private", "Nothing leaves the cluster."),
            point(
                "Only when you want",
                "Nobody can send you anything until you turn receiving on, and you accept each transfer."
            ),
        ]
        .spacing(16);
        column![
            text("Share on the cluster.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Send big files straight to another post.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(soon).padding([20, 22])
            ))
            .padding(pad(30., 0., 0., 0.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(plan).padding([20, 22])
            ))
            .padding(pad(14., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }
}
