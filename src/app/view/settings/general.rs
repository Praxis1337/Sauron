//! Settings › General: how Sauron looks, updates and runs, help, and the
//! people who make it.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg, Switch,
    },
    icons::Icon,
    theme::{alpha, boxed, pad, Btn, Colors},
};
use iced::{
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
                    self.stack(6. * 24. + 5. * 2.),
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
                    "Activity log",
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
        let status = container(label(update_text, 12, alpha(update_color, rise))).padding(pad(
            (1. - rise) * 4.,
            0.,
            0.,
            0.,
        ));
        let mut version_col = column![row![
            column![
                row![
                    strong(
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
        .padding([10, 14])];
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

    /// What stands at the end of the version's row: what's new, beside what's
    /// happening while Sauron checks or installs, else what can be done next.
    fn update_button(&self, k: Colors, stage: u8) -> El<'_> {
        // The button's names, and what stands in its place while Sauron
        // works: one width for all of them, so nothing moves.
        const UPDATES: &str = "Updates…";
        const CHECKING: &str = "Checking…";
        const INSTALLING: &str = "Installing…";
        const RESTARTING: &str = "Restarting";
        const ALL: [&str; 4] = [UPDATES, CHECKING, INSTALLING, RESTARTING];
        let released = sauron::updates::is_released();
        let ready = self.update_release.is_some() && released;
        let t = self.t();
        let main: El = if self.update_checking || self.update_busy {
            // Busy: a spinner and what's happening; nothing to press.
            let says = |words: &'static str| -> El {
                row![spinner(k.secondary, 13., t), strong(words, 13, k.secondary)]
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .into()
            };
            let now = if self.update_checking {
                CHECKING
            } else if stage == sauron::updates::RESTARTING {
                RESTARTING
            } else {
                INSTALLING
            };
            container(steady(says(now), ALL.map(says)))
                .padding([7, 16])
                .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 999.))
                .into()
        } else if ready {
            // Ready: the Update button, in a soft light that settles. It
            // waits for what's running, but one asked for on Dev is kept
            // for later.
            let (glow, _) = self.update_glow();
            let free = !self.busy && !self.installing_helper;
            container(btn_steady(
                k,
                Btn::Primary,
                Some(Icon::Download),
                "Update",
                &ALL,
                (free || self.updates_itself()).then_some(Msg::DownloadUpdate),
            ))
            .padding(3)
            .style(boxed(
                Color::TRANSPARENT,
                alpha(k.accent, 0.28 * glow),
                3.,
                999.,
            ))
            .into()
        } else {
            btn_steady(
                k,
                Btn::Push,
                Some(Icon::Refresh),
                UPDATES,
                &ALL,
                released.then_some(Msg::CheckUpdates),
            )
            .into()
        };
        let news = if ready || self.update_busy {
            // The release notes, in the update pop-up.
            Msg::ShowUpdates
        } else {
            // The tour of the last big update, again.
            Msg::ShowNews
        };
        row![btn(k, Btn::Plain, None, "What's new", Some(news)), main]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
    }

    /// The update channel. Moving to Dev asks first.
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
        row![
            column![
                strong("Update channel", 13, k.text),
                container(label(channel_text, 12, alpha(k.secondary, fade))).padding(pad(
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
        .padding([10, 14])
        .into()
    }
}
