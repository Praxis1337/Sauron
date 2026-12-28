//! Settings › General: how Sauron looks, updates and runs, help, and the
//! people who make it.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg, Switch,
    },
    icons::{icon, Icon},
    theme::{alpha, boxed, pad, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, row, Space},
    Alignment, Color, Length,
};
use sauron::config::ThemeMode;

impl App {
    /// Settings › General: Sauron's look, its updates, how it runs, and who
    /// makes it.
    pub(super) fn general_settings(&self, k: Colors) -> Groups<'_> {
        let stack_theme = self.stack(segmented_width(&ThemeMode::ALL.map(ThemeMode::label)));
        let appearance = segmented(
            k,
            ThemeMode::ALL
                .into_iter()
                .map(|m| (m.label(), Msg::SetTheme(m), self.c.theme == m))
                .collect(),
            self.slid("theme"),
            stack_theme.then_some(self.settings_row_width()),
        );
        let released = sauron::updates::is_released();
        vec![
            ("Look", vec![
                setting_wide(k, "Appearance", None, appearance, stack_theme),
                setting_wide(
                    k,
                    "Accent colour",
                    None,
                    self.accent_swatches(k),
                    self.stack(6. * 18. + 5. * 8.),
                ),
            ]),
            ("Updates", vec![self.version_row(k), self.channel_row(k)]),
            ("Running", vec![
                setting(
                    k,
                    "Start at login",
                    Some(if released {
                        "Opens in the background when you log in to a post.".into()
                    } else {
                        "Released builds only.".into()
                    }),
                    if released {
                        switch(
                            k,
                            self.c.start_at_login,
                            18,
                            self.flip_setting(Switch::StartAtLogin),
                            |v| Msg::Toggle(Switch::StartAtLogin, v),
                        )
                    } else {
                        Space::new().width(0).into()
                    },
                ),
                setting(
                    k,
                    "GNOME dock & startup",
                    Some(if released {
                        "Pin Sauron to GNOME's favourites bar, refresh its app-list entry, and turn on Start at login.".into()
                    } else {
                        "Released builds only.".into()
                    }),
                    if released {
                        btn(
                            k,
                            Btn::Push,
                            Some(Icon::Desktop),
                            "Pin & enable",
                            Some(Msg::PinFavoriteAndStartup),
                        )
                        .into()
                    } else {
                        Space::new().width(0).into()
                    },
                ),
                setting(
                    k,
                    "Turn off Sauron",
                    Some("Closing the window keeps Sauron running. Turning it off stops monitoring, Log time and Share until you open it again.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Power),
                        "Turn off",
                        (!self.busy).then_some(Msg::Quit),
                    )
                    .into(),
                ),
            ]),
            ("Help", vec![
                setting(
                    k,
                    "Audit log",
                    Some("Full log of all monitored connections (including ignored ones), SSH commands, and alerts.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::List),
                        "Open…",
                        Some(Msg::OpenAuditLog),
                    )
                    .into(),
                ),
                setting(
                    k,
                    "Bug report",
                    Some("Version, login entries, CPU and memory per thread, system, settings, and app diagnostics (without monitoring audits), kept in Sauron's folder.".into()),
                    btn(k, Btn::Push, Some(Icon::List), "Open…", Some(Msg::BugReport)).into(),
                ),
            ]),
            ("By Praxis Club", self.credit_rows(k)),
        ]
    }

    /// The version running and what the last check for updates found, all in
    /// place: checking spins, a ready update pulses, an install shows its
    /// progress along the row, and every new status line rises in.
    fn version_row(&self, k: Colors) -> El<'_> {
        // Read once, so the line and the button never tell two stages.
        let stage = self.update_stage.load(std::sync::atomic::Ordering::Relaxed);
        let (update_text, update_color) = self.update_status(k, stage);
        let dev_build = sauron::updates::built_channel() == sauron::updates::Channel::Dev;
        let (tag, tag_color) = if !sauron::updates::is_released() {
            ("LOCAL", k.secondary)
        } else if dev_build {
            ("DEV", k.accent)
        } else {
            ("BETA", k.success)
        };
        // The status line rises into place whenever it changes.
        let rise = ease_out(since(self.update_anim_at, 0.3));
        let status = container(label(update_text, 11, alpha(update_color, rise))).padding(pad(
            (1. - rise) * 4.,
            0.,
            0.,
            0.,
        ));
        let mut version_col = column![row![
            column![
                row![
                    label(
                        format!("Sauron {}", sauron::updates::installed()),
                        13,
                        k.text
                    ),
                    container(strong(tag, 10, tag_color))
                        .padding([1, 7])
                        .style(boxed(
                            alpha(tag_color, 0.12),
                            alpha(tag_color, 0.4),
                            1.,
                            999.
                        )),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                status,
            ]
            .spacing(2)
            .width(Length::Fill),
            self.update_button(k, stage),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])];
        if self.update_busy {
            // The install's progress, along the row's bottom edge.
            version_col = version_col.push(container(self.install_bar(k)).padding([0, 12]));
        }
        version_col.into()
    }

    /// The line under the version, and its colour. `stage` is how far an
    /// install is (`update_stage`).
    fn update_status(&self, k: Colors, stage: u8) -> (String, Color) {
        let dev_channel = self.c.update_channel == sauron::updates::Channel::Dev;
        let dev_build = sauron::updates::built_channel() == sauron::updates::Channel::Dev;
        if !sauron::updates::is_released() {
            (
                "Built on this post, so it doesn't update itself.".to_string(),
                k.secondary,
            )
        } else if self.update_busy {
            (
                match (stage, self.downloaded()) {
                    (sauron::updates::DOWNLOADING, Some(part)) => {
                        format!("Downloading… {}%", (part * 100.) as u32)
                    }
                    (sauron::updates::DOWNLOADING, None) => {
                        "Downloading and checking the signature…".into()
                    }
                    (sauron::updates::INSTALLING, _) => "Installing…".into(),
                    _ => "Installed. Restarting Sauron…".into(),
                },
                k.secondary,
            )
        } else if self.update_checking {
            (
                format!(
                    "Checking the {} channel…",
                    if dev_channel { "dev" } else { "beta" }
                ),
                k.secondary,
            )
        } else if let Some(error) = &self.update_failed {
            (error.clone(), k.danger)
        } else if let Some(release) = &self.update_release {
            (
                format!(
                    "{}{} is ready · signed",
                    if dev_build && !dev_channel {
                        "Beta "
                    } else {
                        ""
                    },
                    release.version
                ),
                k.accent,
            )
        } else if let Some(at) = self.update_checked_at {
            (
                match at.elapsed().as_secs() / 60 {
                    0 => "Up to date · checked just now".to_string(),
                    1 => "Up to date · checked 1 min ago".to_string(),
                    m if m < 60 => format!("Up to date · checked {m} min ago"),
                    m => format!("Up to date · checked {} h ago", m / 60),
                },
                k.secondary,
            )
        } else {
            ("Signed releases only".to_string(), k.secondary)
        }
    }

    /// What stands at the end of the version's row: what's happening while
    /// Sauron checks or installs, else what can be done next.
    fn update_button(&self, k: Colors, stage: u8) -> El<'_> {
        let released = sauron::updates::is_released();
        let t = self.t();
        let working = self.update_checking || self.update_busy;
        if working {
            // Busy: a spinner and what's happening; nothing to press.
            container(
                row![
                    spinner(k.secondary, 13., t),
                    label(
                        if self.update_checking {
                            "Checking…"
                        } else if stage == sauron::updates::RESTARTING {
                            "Restarting"
                        } else {
                            "Installing…"
                        },
                        13,
                        k.secondary,
                    ),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([6, 14])
            .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 8.))
            .into()
        } else if self.update_release.is_some() && released {
            // Ready: the Update button, with a soft pulse around it.
            // Reduce motion: a steady glow.
            let glow = if self.calm() {
                1.
            } else {
                0.5 - 0.5 * (t * std::f32::consts::TAU / 2.2).cos()
            };
            row![
                // The release notes, in the update pop-up.
                btn(k, Btn::Plain, None, "What's new", Some(Msg::ShowUpdates)),
                container(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Update",
                    Some(Msg::DownloadUpdate),
                ))
                .padding(3)
                .style(boxed(
                    Color::TRANSPARENT,
                    alpha(k.accent, 0.28 * glow),
                    3.,
                    11.,
                )),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        } else {
            row![
                // The tour of the last big update, again.
                btn(k, Btn::Plain, None, "What's new", Some(Msg::ShowNews)),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Refresh),
                    "Updates…",
                    released.then_some(Msg::CheckUpdates),
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        }
    }

    /// The update channel, and the question asked before moving to Dev.
    fn channel_row(&self, k: Colors) -> El<'_> {
        let released = sauron::updates::is_released();
        let dev_channel = self.c.update_channel == sauron::updates::Channel::Dev;
        let fade = self.slid("channel").map_or(1., |(_, p)| ease_out(p));
        let channel_switch: El = if released {
            segmented(
                k,
                vec![
                    ("Beta", Msg::Toggle(Switch::DevBuilds, false), !dev_channel),
                    ("Dev", Msg::AskDevBuilds, dev_channel),
                ],
                self.slid("channel"),
                None,
            )
        } else {
            Space::new().width(0).into()
        };
        let channel_text = if !released {
            "Released builds only."
        } else if dev_channel {
            "Dev: the newest features from the dev branch, for testers. Less tested."
        } else {
            "Beta: tested releases. Choose Dev to get new features first."
        };
        // Laid out like every other setting (title, then its line right
        // under it), the line fading in fresh when the channel changes.
        let channel_row: El = row![
            column![
                label("Update channel", 13, k.text),
                container(label(channel_text, 11, alpha(k.secondary, fade))).padding(pad(
                    (1. - fade) * 3.,
                    0.,
                    0.,
                    0.
                )),
            ]
            .spacing(2)
            .width(Length::Fill),
            channel_switch,
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])
        .into();
        if released && self.confirm_dev_builds {
            let warning = column![
                row![
                    icon(Icon::AlertTriangle, 16).color(k.warning),
                    strong("Switch to Dev builds?", 13, k.text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                label(
                    "Dev builds get less testing. Features may break or Sauron may crash.",
                    12,
                    k.secondary
                ),
                label(
                    "New ones install by themselves, without asking.",
                    12,
                    k.secondary
                ),
                label(
                    "If you switch back, Beta updates resume once Beta has a higher build number.",
                    12,
                    k.secondary
                ),
                row![
                    btn(
                        k,
                        Btn::Push,
                        None,
                        "Stay on Beta",
                        Some(Msg::Toggle(Switch::DevBuilds, false))
                    ),
                    btn(
                        k,
                        Btn::Primary,
                        None,
                        "Switch to Dev",
                        Some(Msg::Toggle(Switch::DevBuilds, true))
                    ),
                ]
                .spacing(8)
                .width(Length::Fill)
                .wrap()
                .align_x(alignment::Horizontal::Right),
            ]
            .spacing(6)
            .padding(12);
            column![
                channel_row,
                container(container(warning).width(Length::Fill).style(boxed(
                    alpha(k.warning, 0.06),
                    alpha(k.warning, 0.2),
                    1.,
                    8.,
                )))
                .padding(pad(0., 12., 12., 12.)),
            ]
            .into()
        } else {
            channel_row
        }
    }
}
