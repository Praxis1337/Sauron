//! The Tall and Large widget designs, and Vault Wide.
//!
//! - Log time Tall: today, then the week as a list of days.
//! - Session Tall / Large: each area's state; Large adds today's alerts.
//! - Vault Wide / Large: the items as chips, or as tiles that lock or
//!   unlock just that item.
//! - Eyes Tall / Large: the break ring with the screen coat, warmth and
//!   break controls.
//!
//! Share's shapes are in [`super::share_card`].

use super::super::{widgets::*, El};
use super::{
    super::monitor::AREAS,
    cards::{card, card_head, chip, single_line},
    grid::TileLook,
};
use crate::{
    app::{App, Msg, UnlockHow},
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, Column, Row, Space},
    Alignment, Color, Length,
};
use sauron::{
    eye_comfort::EyeTint,
    home_layout::Widget,
    logtime::{DayStatus, WEEKDAY_NAMES},
    vault::{self, Mode},
};
use std::path::PathBuf;

/// How the post is, for the Session widget.
struct SessionInfo {
    alert: bool,
    state: String,
    tag: String,
    sub: &'static str,
}

/// One protected browser or folder, for the Vault widget.
struct VaultItem {
    name: String,
    folders: Vec<PathBuf>,
    open: bool,
    /// Encrypted already (a folder only on the list isn't yet).
    managed: bool,
    browser: bool,
    size: Option<u64>,
}

/// A slightly darker box inside a card.
fn inset(k: Colors) -> Color {
    k.chip
}

/// A box of controls inside a card.
fn inset_box<'a>(k: Colors, body: El<'a>) -> El<'a> {
    container(body)
        .width(Length::Fill)
        .padding([10, 12])
        .style(fill(inset(k), 12.))
        .into()
}

/// A day's bar as a share of the busiest day.
fn day_meter<'a>(k: Colors, frac: f32, color: Color, height: f32) -> El<'a> {
    let p = (frac.clamp(0., 1.) * 100.).round() as u16;
    let inner: El<'a> = if p == 0 {
        Space::new().width(Length::Fill).height(height).into()
    } else {
        row![
            container(Space::new().height(height))
                .width(Length::FillPortion(p))
                .style(fill(color, height / 2.)),
            Space::new()
                .width(Length::FillPortion(100 - p.min(99)))
                .height(height),
        ]
        .into()
    };
    container(inner)
        .width(Length::Fill)
        .style(fill(k.track, height / 2.))
        .into()
}

impl App {
    // ------------------------------------------------------------ Log time

    /// Log time Tall: today's time, then each day of the week with a bar.
    pub(super) fn logtime_tall(&self, k: Colors, h: f32, look: TileLook) -> El<'_> {
        let snap = &self.logtime.snap;
        let hours = self.log_time_hours();
        let week = hours.week;
        let locked = snap.currently_locked;
        let most = week
            .slots
            .iter()
            .map(|s| s.active_secs)
            .max()
            .unwrap_or(0)
            .max(4 * 3600) as f32;
        let past = if k.dark { rgb(0x4a4742) } else { rgb(0xd6cfbf) };
        let mut days = Column::new().spacing(if h > 260. { 6 } else { 3 });
        for slot in &week.slots {
            let today = slot.status == DayStatus::Today;
            let upcoming = slot.status == DayStatus::Upcoming;
            let fg = if today { k.accent } else { k.tertiary };
            let time = if upcoming || slot.active_secs == 0 {
                "·".to_string()
            } else {
                sauron::logtime::format_hm(slot.active_secs, true)
            };
            days = days.push(
                row![
                    container(if today {
                        strong(WEEKDAY_NAMES[(slot.weekday % 7) as usize], 11, fg)
                    } else {
                        label(WEEKDAY_NAMES[(slot.weekday % 7) as usize], 11, fg)
                    })
                    .width(30),
                    day_meter(
                        k,
                        if upcoming {
                            0.
                        } else {
                            slot.active_secs as f32 / most
                        },
                        if today { k.accent } else { past },
                        6.,
                    ),
                    container(label(time, 11, fg))
                        .width(48)
                        .align_x(alignment::Horizontal::Right),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        card(
            k,
            false,
            look,
            [14, 16],
            column![
                card_head(
                    k,
                    Widget::LogTime,
                    false,
                    self.logtime_word(),
                    None,
                    Some(sauron::logtime::format_hm(hours.days[0], true)),
                ),
                row![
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
                .align_y(Alignment::Center),
                Space::new().height(8),
                days,
                Space::new().height(Length::Fill),
                label(
                    format!(
                        "{} {}",
                        sauron::logtime::format_hm(week.total_secs, true),
                        if hours.extended_period() {
                            "this period"
                        } else {
                            "this week"
                        }
                    ),
                    11,
                    k.tertiary
                ),
            ]
            .spacing(4)
            .height(Length::Fill),
        )
    }

    // ------------------------------------------------------------- Session

    fn session_info(&self) -> SessionInfo {
        let review = self.to_review();
        let alert = review > 0;
        let state = if alert {
            format!("{} to review", review)
        } else if !self.active() {
            "Paused".to_string()
        } else if self.limited_coverage() {
            "Some checks off".to_string()
        } else {
            "All good".to_string()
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
        SessionInfo {
            alert,
            state,
            tag,
            sub,
        }
    }

    /// Session Tall: the state, then each area and how it is.
    pub(super) fn session_tall(&self, k: Colors, look: TileLook) -> El<'_> {
        let s = self.session_info();
        let mut areas = Column::new();
        for (i, (_, name, _, _)) in AREAS.into_iter().enumerate() {
            let (state, c, _, _) = self.area_state(k, i);
            areas = areas.push(hline(k)).push(
                container(
                    column![
                        row![dot(c, 7.), strong(name, 12, k.text)]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        container(single_line(state, 11, k.tertiary))
                            .padding(iced::Padding::ZERO.left(14)),
                    ]
                    .spacing(2),
                )
                .padding([8, 0]),
            );
        }
        card(
            k,
            s.alert,
            look,
            [14, 16],
            column![
                card_head(k, Widget::Session, s.alert, s.tag, None, Some(s.state)),
                single_line(s.sub, 11, k.tertiary),
                Space::new().height(8),
                areas,
            ]
            .spacing(4)
            .height(Length::Fill),
        )
    }

    /// Session Large: the state, each area as a card, and today's alerts.
    pub(super) fn session_large(&self, k: Colors, look: TileLook) -> El<'_> {
        let s = self.session_info();
        let mut cards = Row::new().spacing(8);
        for (i, (_, _, short, _)) in AREAS.into_iter().enumerate() {
            let (state, c, alert, _) = self.area_state(k, i);
            cards = cards.push(
                container(
                    column![
                        row![dot(c, 7.), strong(short, 12, k.text)]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        label(state, 11, k.tertiary)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(4),
                )
                .width(Length::Fill)
                .padding([9, 10])
                .style(boxed(
                    inset(k),
                    if alert {
                        alpha(k.accent, 0.5)
                    } else {
                        k.separator
                    },
                    1.,
                    12.,
                )),
            );
        }
        // Today: each area that had alerts, how many, and the last one.
        let mut today = Column::new().spacing(6);
        today = today.push(caps("Today", k.secondary));
        let mut any = false;
        for (i, (_, name, _, _)) in AREAS.into_iter().enumerate() {
            let stats = &self.areas[i];
            let n = stats.today();
            if n == 0 {
                continue;
            }
            any = true;
            let (_, c, _, _) = self.area_state(k, i);
            let at = stats
                .last()
                .map(|t| t.format("%H:%M").to_string())
                .unwrap_or_default();
            today = today.push(
                row![
                    mono(at, k.tertiary).size(11),
                    dot(c, 7.),
                    single_line(
                        format!("{name}: {n} alert{} today", if n == 1 { "" } else { "s" }),
                        12,
                        k.text
                    ),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        if !any {
            today = today.push(label(
                if self.active() {
                    "No alerts today. Checked every half second."
                } else {
                    "No alerts today. Checks are paused."
                },
                11,
                k.tertiary,
            ));
        }
        card(
            k,
            s.alert,
            look,
            [16, 18],
            column![
                card_head(k, Widget::Session, s.alert, s.tag, None, Some(s.state))
                    .push(single_line(s.sub, 11, k.tertiary)),
                cards,
                today,
            ]
            .spacing(12)
            .height(Length::Fill),
        )
    }

    // --------------------------------------------------------------- Vault

    /// Each protected browser and folder, open or locked.
    fn vault_items(&self) -> Vec<VaultItem> {
        let (browsers, folders) = self.vault_lists();
        let mut items: Vec<VaultItem> = browsers
            .iter()
            .filter(|(_, f, _, protected, _)| *protected && !f.is_empty())
            .map(|(b, f, _, _, size)| VaultItem {
                name: browser_title(b).to_string(),
                open: f.iter().any(|d| self.shows_open(d)),
                managed: f.iter().all(|d| vault::managed(&self.p, d)),
                folders: f.clone(),
                browser: true,
                size: *size,
            })
            .collect();
        items.extend(folders.iter().map(|(_, d)| {
            VaultItem {
                name: d
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| d.display().to_string()),
                open: self.shows_open(d),
                managed: vault::managed(&self.p, d),
                folders: vec![d.clone()],
                browser: false,
                size: None,
            }
        }));
        items
    }

    /// The Vault's state in a few words, its colour, and the line under it.
    fn vault_summary(&self, k: Colors, items: &[VaultItem]) -> (String, Color, String) {
        let open: Vec<&VaultItem> = items.iter().filter(|i| i.open).collect();
        if items.is_empty() {
            (
                "Not set up".into(),
                k.tertiary,
                "Encrypt browsers & folders".into(),
            )
        } else if !open.is_empty() {
            let names: Vec<&str> = open.iter().map(|i| i.name.as_str()).collect();
            (
                format!("{} of {} open", open.len(), items.len()),
                k.warning,
                format!("{} open", names.join(", ")),
            )
        } else {
            (
                "All locked".into(),
                k.success,
                format!(
                    "{} protected item{}",
                    items.len(),
                    if items.len() == 1 { "" } else { "s" }
                ),
            )
        }
    }

    /// What clicking an item does: lock it when open, unlock just it (the
    /// way that worked last) when locked, or open the Vault tab when it
    /// isn't encrypted yet. Nothing while customizing or busy.
    fn vault_item_msg(&self, item: &VaultItem, editing: bool) -> Option<Msg> {
        if editing || self.busy {
            return None;
        }
        Some(if !item.managed {
            Msg::Tab(sauron::cli::Tab::Vault)
        } else if item.open {
            Msg::LockItem(item.name.clone(), item.folders.clone())
        } else {
            // The way that worked last, unless it was turned off since.
            let ways = self.unlock_ways(&item.folders);
            let last = self.last_opened_how.filter(|how| ways.contains(how));
            let how = last.unwrap_or(if self.face_enrolled {
                UnlockHow::Face
            } else if self.phone_enrolled {
                UnlockHow::Phone
            } else {
                UnlockHow::Password
            });
            Msg::UnlockItem(item.name.clone(), item.folders.clone(), how)
        })
    }

    /// Vault Wide: the state, the items as chips, and Lock all.
    pub(super) fn vault_wide(&self, k: Colors, look: TileLook) -> El<'_> {
        let items = self.vault_items();
        let any_open = items.iter().any(|i| i.open);
        let (state, _, _) = self.vault_summary(k, &items);
        let lock_all = any_open.then(|| -> El<'_> {
            button(label("Lock all", 11, k.text))
                .padding([3, 10])
                .on_press_maybe((!look.editing && !self.busy).then_some(Msg::LockAll))
                .style(button_paint(k, Btn::Push))
                .into()
        });
        let chips: El<'_> = if items.is_empty() {
            single_line("Protect a browser or folder to start.", 12, k.secondary)
        } else {
            let mut r = Row::new().spacing(6);
            for i in &items {
                r = r.push(chip(k, &i.name, if i.open { k.warning } else { k.success }));
            }
            container(r).clip(true).into()
        };
        card(
            k,
            false,
            look,
            [14, 18],
            card_head(
                k,
                Widget::Vault,
                any_open,
                self.vault_tag(),
                lock_all,
                Some(state),
            )
            .push(chips),
        )
    }

    /// Vault Large: each item as a tile that locks or unlocks just it.
    pub(super) fn vault_large(&self, k: Colors, h: f32, look: TileLook) -> El<'_> {
        let items = self.vault_items();
        let any_open = items.iter().any(|i| i.open);
        let (state, _, sub) = self.vault_summary(k, &items);
        let idle = !look.editing && !self.busy;
        let action: El<'_> = if any_open {
            btn(
                k,
                Btn::Push,
                Some(Icon::Lock),
                "Lock all",
                idle.then_some(Msg::LockAll),
            )
            .into()
        } else if matches!(self.count, Ok(n) if n > 0) {
            btn(
                k,
                Btn::Push,
                Some(Icon::LockOpen),
                "Unlock all",
                idle.then_some(Msg::Open(Mode::Decrypt)),
            )
            .into()
        } else {
            Space::new().into()
        };

        let tile = |it: &VaultItem| -> El<'_> {
            let (word, c) = if !it.managed {
                ("Not encrypted", k.tertiary)
            } else if it.open {
                ("Open", k.warning)
            } else {
                ("Locked", k.success)
            };
            let detail = match it.size {
                Some(s) => format!("{word} · {}", sauron::share::format_bytes(s)),
                None => word.to_string(),
            };
            let glyph = container(
                icon(
                    if it.browser {
                        Icon::World
                    } else {
                        Icon::Folder
                    },
                    14,
                )
                .color(if it.browser { k.accent } else { k.text }),
            )
            .width(30)
            .height(30)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(
                if it.browser {
                    alpha(k.accent, 0.14)
                } else {
                    k.track
                },
                9.,
            ));
            let body = container(
                row![
                    glyph,
                    column![
                        single_line(&it.name, 13, k.text),
                        single_line(detail, 11, k.tertiary)
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    dot(c, 7.),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([9, 11])
            .style(boxed(
                inset(k),
                if it.open {
                    alpha(k.warning, 0.45)
                } else {
                    k.separator
                },
                1.,
                12.,
            ));
            button(body)
                .padding(0)
                .width(Length::Fill)
                .on_press_maybe(self.vault_item_msg(it, look.editing))
                .style(button_paint(k, Btn::Plain))
                .into()
        };
        // Two per row, as many rows as fit, then "Protect a folder". The
        // header (~88 px), the hint, the gaps and the padding take ~172 px;
        // each row of tiles ~60 px with its gap.
        let rows_fit = (((h - 172.) / 60.).floor() as usize).max(1);
        let mut cells: Vec<El<'_>> = items.iter().take(rows_fit * 2 - 1).map(tile).collect();
        let more = items.len().saturating_sub(cells.len());
        let last: El<'_> = if more > 0 {
            container(label(format!("+{more} more in Vault"), 12, k.secondary))
                .width(Length::Fill)
                .padding([15, 11])
                .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 12.))
                .into()
        } else {
            button(
                container(
                    row![
                        icon(Icon::Plus, 12).color(k.secondary),
                        label("Protect a folder", 12, k.secondary)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([15, 11])
                .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 12.)),
            )
            .padding(0)
            .width(Length::Fill)
            .on_press_maybe(idle.then_some(Msg::Open(Mode::Encrypt)))
            .style(button_paint(k, Btn::Plain))
            .into()
        };
        cells.push(last);
        let mut grid = Column::new().spacing(8);
        let mut it = cells.into_iter();
        while let Some(a) = it.next() {
            let b: El<'_> = it
                .next()
                .unwrap_or_else(|| Space::new().width(Length::Fill).into());
            grid = grid.push(row![a, b].spacing(8));
        }
        card(
            k,
            false,
            look,
            [16, 18],
            column![
                card_head(
                    k,
                    Widget::Vault,
                    any_open,
                    self.vault_tag(),
                    Some(action),
                    Some(state)
                )
                .push(single_line(sub, 11, k.tertiary)),
                grid,
                Space::new().height(Length::Fill),
                label(
                    "Click an item to lock or unlock just that one.",
                    11,
                    k.tertiary
                ),
            ]
            .spacing(12)
            .height(Length::Fill),
        )
    }

    // ---------------------------------------------------------------- Eyes

    /// The warmth colours, as small round buttons.
    fn tint_swatches<'a>(&self, k: Colors, size: f32, editing: bool) -> El<'a> {
        let ec = &self.c.eye_comfort;
        let mut r = Row::new().spacing(6).align_y(Alignment::Center);
        for t in EyeTint::ALL {
            let on = t == ec.tint;
            r = r.push(
                button(
                    container(Space::new().width(size).height(size)).style(boxed(
                        rgb(t.swatch_hex()),
                        if on { k.text } else { Color::TRANSPARENT },
                        2.,
                        size / 2.,
                    )),
                )
                .padding(0)
                .on_press_maybe((!editing).then_some(Msg::EyeTint(t)))
                .style(button_paint(k, Btn::Plain)),
            );
        }
        r.into()
    }

    fn coat_slider<'a>(&self, k: Colors, editing: bool) -> El<'a> {
        let ec = &self.c.eye_comfort;
        if editing {
            return Space::new().height(22).into();
        }
        slide(
            k,
            if ec.dim_enabled { ec.dim_level } else { 0 },
            Msg::EyeDimLevel,
        )
    }

    /// Eyes Tall: break countdown header, Screen coat group, and Breaks group.
    pub(super) fn eyes_tall(&self, k: Colors, look: TileLook) -> El<'_> {
        let ec = &self.c.eye_comfort;
        let idle = !look.editing;
        let mins = self.eyes.timer.remaining_secs().div_ceil(60);
        // Short, so the serif value fits one column.
        let break_line = if ec.reminder_enabled {
            format!("Break {mins}m")
        } else {
            "Breaks off".to_string()
        };
        let coat_switch: El<'_> = if idle {
            switch(
                k,
                ec.dim_enabled,
                14,
                self.flip("eye_dim"),
                Msg::EyeDimToggle,
            )
        } else {
            label(if ec.dim_enabled { "On" } else { "Off" }, 11, k.tertiary).into()
        };
        let breaks_switch: El<'_> = if idle {
            switch(
                k,
                ec.reminder_enabled,
                14,
                self.flip("eye_reminder"),
                Msg::EyeReminderToggle,
            )
        } else {
            label(
                if ec.reminder_enabled { "On" } else { "Off" },
                11,
                k.tertiary,
            )
            .into()
        };
        let mut intervals = Row::new().spacing(2);
        for m in sauron::eye_comfort::INTERVAL_OPTIONS {
            let on = ec.interval_mins == m;
            intervals = intervals.push(
                button(
                    container(label(
                        format!("{m}m"),
                        11,
                        if on { k.text } else { k.secondary },
                    ))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([4, 0])
                .on_press_maybe((idle && ec.reminder_enabled).then_some(Msg::EyeInterval(m)))
                .style(button_paint(k, if on { Btn::Push } else { Btn::Plain })),
            );
        }
        card(
            k,
            false,
            look,
            [14, 14],
            column![
                card_head(
                    k,
                    Widget::Eyes,
                    ec.dim_enabled,
                    if ec.reminder_enabled {
                        format!("Every {} min", ec.interval_mins)
                    } else {
                        "Off".into()
                    },
                    None,
                    Some(break_line)
                ),
                inset_box(
                    k,
                    column![
                        row![
                            strong("Screen coat", 12, k.text),
                            fill_w(),
                            label(
                                if ec.dim_enabled {
                                    format!("{}%", ec.dim_level)
                                } else {
                                    "Off".into()
                                },
                                11,
                                k.secondary
                            ),
                            coat_switch,
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        self.coat_slider(k, look.editing),
                        container(self.tint_swatches(k, 14., look.editing))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    ]
                    .spacing(8)
                    .into()
                ),
                inset_box(
                    k,
                    column![
                        row![strong("Breaks", 12, k.text), fill_w(), breaks_switch]
                            .align_y(Alignment::Center),
                        container(intervals).padding(2).style(fill(k.track, 8.)),
                    ]
                    .spacing(6)
                    .into()
                ),
            ]
            .spacing(10)
            .height(Length::Fill),
        )
    }

    /// Eyes Large: full-width break status, screen coat, warmth, and break interval.
    pub(super) fn eyes_large(&self, k: Colors, look: TileLook) -> El<'_> {
        let ec = &self.c.eye_comfort;
        let idle = !look.editing;
        let mins = self.eyes.timer.remaining_secs().div_ceil(60);
        let title = if ec.reminder_enabled {
            format!("Break in {mins} min")
        } else {
            "Breaks off".to_string()
        };
        let mut intervals = Row::new().spacing(2);
        for m in sauron::eye_comfort::INTERVAL_OPTIONS {
            let on = ec.interval_mins == m;
            intervals = intervals.push(
                button(
                    container(label(
                        format!("{m} min"),
                        11,
                        if on { k.text } else { k.secondary },
                    ))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([5, 0])
                .on_press_maybe((idle && ec.reminder_enabled).then_some(Msg::EyeInterval(m)))
                .style(button_paint(k, if on { Btn::Push } else { Btn::Plain })),
            );
        }
        let coat_switch: El<'_> = if idle {
            switch(
                k,
                ec.dim_enabled,
                14,
                self.flip("eye_dim"),
                Msg::EyeDimToggle,
            )
        } else {
            Space::new().into()
        };
        let breaks_switch: El<'_> = if idle {
            switch(
                k,
                ec.reminder_enabled,
                14,
                self.flip("eye_reminder"),
                Msg::EyeReminderToggle,
            )
        } else {
            Space::new().into()
        };
        card(
            k,
            false,
            look,
            [16, 18],
            column![
                card_head(
                    k,
                    Widget::Eyes,
                    ec.dim_enabled,
                    if ec.reminder_enabled {
                        format!("Every {} min", ec.interval_mins)
                    } else {
                        "Off".into()
                    },
                    None,
                    Some(title)
                ),
                inset_box(
                    k,
                    column![
                        row![
                            strong("Screen coat", 12, k.text),
                            fill_w(),
                            label(
                                if ec.dim_enabled {
                                    format!("{}%", ec.dim_level)
                                } else {
                                    "Off".into()
                                },
                                11,
                                k.secondary
                            ),
                            coat_switch,
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        self.coat_slider(k, look.editing),
                        row![
                            label("Warmth", 11, k.tertiary),
                            fill_w(),
                            self.tint_swatches(k, 16., look.editing)
                        ]
                        .align_y(Alignment::Center),
                    ]
                    .spacing(8)
                    .into()
                ),
                inset_box(
                    k,
                    column![
                        row![strong("Breaks every", 12, k.text), fill_w(), breaks_switch]
                            .align_y(Alignment::Center),
                        container(intervals).padding(2).style(fill(k.track, 8.)),
                    ]
                    .spacing(8)
                    .into()
                ),
            ]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn home_does_not_say_all_good_when_checks_cannot_run() {
        let home = std::env::temp_dir().join(format!("sauron-home-checks-{}", std::process::id()));
        let (mut app, _) = crate::app::App::new((
            sauron::config::AppPaths::from_home(home.clone()),
            sauron::config::Config::default(),
            sauron::cli::Tab::Home,
        ));
        app.c.monitoring = true;
        app.c.watch_sessions = true;
        app.sessions_unavailable = false;
        let k = app.k();
        let area = |app: &crate::app::App| app.area_state(k, 0).0;
        assert_ne!(area(&app), "Some checks can’t run");
        app.sessions_unavailable = true;
        assert_eq!(app.session_info().state, "Some checks off");
        assert_eq!(area(&app), "Some checks can’t run");
        // Paused comes first.
        app.c.monitoring = false;
        assert_eq!(app.session_info().state, "Paused");
        let _ = std::fs::remove_dir_all(home);
    }
}
