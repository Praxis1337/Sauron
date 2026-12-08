//! Eyes Comfort page: non-gamma screen dimming & color tint controls,
//! 20-20-20 eye-break reminder, and the "How it works" info sheet.

use super::super::{App, Msg};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, row, scrollable, slider, text, Column, Row, Space},
    Alignment, Color, Length, Theme,
};
use sauron::eye_comfort::{format_countdown, EyeTint, INTERVAL_OPTIONS};

impl App {
    pub(super) fn eyes(&self, k: Colors) -> El<'_> {
        let ec = &self.c.eye_comfort;
        let eff_pct = ec.effective_opacity_pct();
        let dim_badge = if ec.dim_enabled && eff_pct > 0 {
            if ec.tint == EyeTint::Neutral {
                format!("{eff_pct}% dim")
            } else {
                format!("{eff_pct}% coat · {}", ec.tint.label())
            }
        } else {
            "Off".into()
        };

        let info_btn = btn(
            k,
            Btn::Push,
            Some(Icon::InfoCircle),
            "How it works",
            Some(Msg::EyeShowInfo),
        );

        let header = row![
            container(page_intro(
                k,
                "Eyes Comfort",
                "Soften screen glare without touching hardware gamma, and rest your eyes with 20-20-20 breaks.",
            ))
            .width(Length::Fill),
            info_btn,
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        // ── Card 1: Screen Dimming & Color Tint ──────────────────────────────
        let dim_header = row![
            column![
                strong("Screen dimming & tint", 15, k.text),
                label(
                    "Click-through translucent coat across your desktop. No gamma changes.",
                    12,
                    k.secondary,
                ),
            ]
            .spacing(3)
            .width(Length::Fill),
            container(label(
                dim_badge,
                11,
                if ec.dim_enabled { k.accent } else { k.tertiary }
            ))
            .padding([4, 10])
            .style(fill(
                if ec.dim_enabled {
                    alpha(k.accent, if k.dark { 0.16 } else { 0.12 })
                } else {
                    k.track
                },
                999.,
            )),
            switch(
                k,
                ec.dim_enabled,
                18,
                self.flip("eye_dim"),
                Msg::EyeDimToggle
            ),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let dim_slider_row = column![
            row![
                strong("Dimming intensity", 13, k.text),
                fill_w(),
                label(format!("{}%", ec.dim_level), 12, k.secondary),
            ]
            .align_y(Alignment::Center),
            slider(0..=100, ec.dim_level, Msg::EyeDimLevel)
                .width(Length::Fill)
                .step(1u8),
        ]
        .spacing(6);

        let mut swatch_row = Row::new().spacing(8).align_y(Alignment::Center);
        for tint in EyeTint::ALL {
            let active = ec.tint == tint;
            let swatch_color = rgb(tint.swatch_hex());
            swatch_row = swatch_row.push(
                button(
                    row![
                        container(Space::new().width(12).height(12))
                            .style(fill(swatch_color, 999.)),
                        text(tint.label())
                            .size(12)
                            .color(if active { k.text } else { k.secondary })
                            .font(ui_font(if active {
                                Weight::Semibold
                            } else {
                                Weight::Medium
                            })),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([6, 10])
                .on_press(Msg::EyeTint(tint))
                .style(move |_: &Theme, status| button::Style {
                    background: Some(
                        if active {
                            alpha(k.accent, if k.dark { 0.18 } else { 0.13 })
                        } else if status == button::Status::Hovered {
                            alpha(k.text, 0.08)
                        } else {
                            k.track
                        }
                        .into(),
                    ),
                    border: iced::Border {
                        color: if active { k.accent } else { k.separator },
                        width: if active { 1.5 } else { 1. },
                        radius: 999.into(),
                    },
                    ..Default::default()
                }),
            );
        }

        let mut dim_card_body = Column::new()
            .spacing(16)
            .push(dim_header)
            .push(dim_slider_row)
            .push(column![strong("Color tint", 13, k.text), swatch_row,].spacing(8));

        if ec.tint != EyeTint::Neutral {
            dim_card_body = dim_card_body.push(
                column![
                    row![
                        strong("Tint warmth / strength", 13, k.text),
                        fill_w(),
                        label(format!("{}%", ec.tint_strength), 12, k.secondary),
                    ]
                    .align_y(Alignment::Center),
                    slider(0..=100, ec.tint_strength, Msg::EyeTintStrength)
                        .width(Length::Fill)
                        .step(1u8),
                ]
                .spacing(6),
            );
        }

        dim_card_body = dim_card_body.push(label(
            "Safety cap: total screen coat never exceeds 78% opacity so text always stays readable.",
            11,
            k.tertiary,
        ));

        let dim_card = container(dim_card_body)
            .width(Length::Fill)
            .padding(20)
            .style(boxed(k.group, k.separator, 1., 14.));

        // ── Card 2: 20-20-20 Eye-Break Reminder ──────────────────────────────
        let interval_idx = match ec.interval_mins {
            20 => 0,
            30 => 1,
            _ => 2,
        };
        let mut interval_pills = Row::new().spacing(6).align_y(Alignment::Center);
        for (idx, mins) in INTERVAL_OPTIONS.iter().enumerate() {
            let active = idx == interval_idx;
            interval_pills = interval_pills.push(
                button(
                    text(format!("{mins} min"))
                        .size(12)
                        .color(if active { Color::WHITE } else { k.secondary })
                        .font(ui_font(if active {
                            Weight::Semibold
                        } else {
                            Weight::Medium
                        })),
                )
                .padding([6, 12])
                .on_press(Msg::EyeInterval(*mins))
                .style(button_paint(
                    k,
                    if active { Btn::Primary } else { Btn::Push },
                )),
            );
        }

        let countdown_text = if !ec.reminder_enabled {
            "Off".to_string()
        } else if self.eyes.timer.break_active && self.eyes.timer.remaining_secs() > 0 {
            // The note before the break is up.
            "Break soon".to_string()
        } else if self.eyes.timer.break_active {
            "Break in progress".to_string()
        } else if self.eyes.timer.paused_by_lock() {
            "Paused · locked".to_string()
        } else if self.eyes.timer.away() {
            "Away · counts as a break".to_string()
        } else {
            format_countdown(self.eyes.timer.remaining_secs())
        };

        let progress_pct = if ec.reminder_enabled {
            self.eyes.timer.progress()
        } else {
            0.0
        };
        let done_portion = (progress_pct * 1000.0).round().clamp(0.0, 1000.0) as u16;
        let rem_portion = 1000u16.saturating_sub(done_portion);
        let progress_inner: El<'_> = if !ec.reminder_enabled || done_portion == 0 {
            Space::new().width(Length::Fill).height(6).into()
        } else if rem_portion == 0 {
            container(Space::new().width(Length::Fill).height(6))
                .width(Length::Fill)
                .style(fill(k.accent, 999.))
                .into()
        } else {
            row![
                container(Space::new().width(Length::Fill).height(6))
                    .width(Length::FillPortion(done_portion))
                    .style(fill(k.accent, 999.)),
                Space::new().width(Length::FillPortion(rem_portion)),
            ]
            .width(Length::Fill)
            .into()
        };
        let progress_bar = container(progress_inner)
            .width(Length::Fill)
            .height(6)
            .style(fill(k.track, 999.));

        let reminder_header = row![
            column![
                strong("20-20-20 eye-break reminder", 15, k.text),
                label(
                    "Every 20 min, look at an object ~20 ft (6+ m) away for 20 seconds. Auto-pauses when locked.",
                    12,
                    k.secondary,
                ),
            ]
            .spacing(3)
            .width(Length::Fill),
            switch(
                k,
                ec.reminder_enabled,
                18,
                self.flip("eye_reminder"),
                Msg::EyeReminderToggle,
            ),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let reminder_controls = row![
            column![
                text(countdown_text)
                    .size(32)
                    .color(k.text)
                    .font(crate::theme::serif_font()),
                label(
                    if ec.reminder_enabled {
                        "Until next 20-second break"
                    } else {
                        "Turn on reminders to start the timer"
                    },
                    12,
                    k.secondary,
                ),
            ]
            .spacing(2),
            fill_w(),
            column![label("Break interval", 11, k.tertiary), interval_pills,]
                .spacing(5)
                .align_x(Alignment::End),
        ]
        .spacing(16)
        .align_y(Alignment::Center);

        let quick_actions = row![
            btn(
                k,
                Btn::Primary,
                Some(Icon::Eye),
                "Take break now",
                (!self.eyes.popup_open).then_some(Msg::EyeTakeBreakNow),
            ),
            btn(
                k,
                Btn::Push,
                None,
                "Postpone 30m",
                ec.reminder_enabled.then_some(Msg::EyePostpone(30))
            ),
            btn(
                k,
                Btn::Push,
                None,
                "Postpone 40m",
                ec.reminder_enabled.then_some(Msg::EyePostpone(40))
            ),
            btn(
                k,
                Btn::Push,
                Some(Icon::Refresh),
                "Reset",
                ec.reminder_enabled.then_some(Msg::EyeResetTimer)
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let reminder_card = container(
            column![
                reminder_header,
                reminder_controls,
                progress_bar,
                quick_actions,
            ]
            .spacing(16),
        )
        .width(Length::Fill)
        .padding(20)
        .style(boxed(k.group, k.separator, 1., 14.));

        let mut page = Column::new()
            .spacing(16)
            .push(header)
            .push(dim_card)
            .push(reminder_card);

        if !self.notice.is_empty() {
            page = page.push(super::widgets::message_bar(
                k,
                super::widgets::Tone::Info,
                None,
                &self.notice,
                None,
                None,
            ));
        }

        scrollable(
            container(page)
                .max_width(760)
                .padding(pad(20., 20., 24., 20.)),
        )
        .style(crate::theme::rail(k))
        .into()
    }

    /// "How it works" modal explaining the 20-20-20 rule and non-gamma dimming.
    pub(super) fn eye_rule_info_sheet(&self, k: Colors) -> El<'_> {
        let close = button(icon(Icon::X, 14).color(k.tertiary))
            .padding(8)
            .on_press(Msg::Close)
            .style(button_paint(k, Btn::Plain));

        let badge = container(icon(Icon::Eye, 18).color(k.accent))
            .width(40)
            .height(40)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(alpha(k.accent, 0.16), 12.));

        let step = |num: &'static str, title: &'static str, body: &'static str| -> El<'_> {
            row![
                container(strong(num, 12, k.accent))
                    .width(24)
                    .height(24)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(alpha(k.accent, 0.14), 999.)),
                column![strong(title, 13, k.text), label(body, 12, k.secondary)]
                    .spacing(3)
                    .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Start)
            .into()
        };

        column![
            row![
                badge,
                column![
                    strong("The 20-20-20 Rule", 15, k.text),
                    label("Prevent digital eye strain during long coding sessions", 12, k.secondary),
                ]
                .spacing(2)
                .width(Length::Fill),
                close,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            step(
                "1",
                "Every 20 minutes (or 30 / 40 min)",
                "Take a brief pause from close-up focus. You can postpone a reminder anytime if you're mid-thought.",
            ),
            step(
                "2",
                "Look ~20 feet (6+ meters) away",
                "Focus on a distant object across the room or out a window. This relaxes the eye's focusing muscles.",
            ),
            step(
                "3",
                "Hold for 20 seconds & blink",
                "Slowly blink a few times to refresh your tear film. When you lock your screen for 20s+, Sauron resets the timer automatically.",
            ),
            step(
                "4",
                "Gentle dimming without gamma changes",
                "The dimming coat uses a click-through transparent layer capped at 78% opacity so your screen never goes black and display gamma stays untouched.",
            ),
            row![
                fill_w(),
                btn(k, Btn::Primary, Some(Icon::Check), "Got it", Some(Msg::Close)),
            ]
            .padding(pad(6., 0., 0., 0.)),
        ]
        .spacing(14)
        .into()
    }
}
