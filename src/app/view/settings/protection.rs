//! Settings › Protection: the security level, what Sauron looks for, the
//! connections it ignores, one's own ports, and how it alerts.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg, Switch,
    },
    icons::Icon,
    theme::{Btn, Colors},
};
use iced::{widget::row, Alignment};
use sauron::config::SecurityPreset;

impl App {
    /// Settings › Protection: how much Sauron watches, what it leaves out,
    /// and how it tells.
    pub(super) fn protection_settings(&self, k: Colors) -> Groups<'_> {
        let alerts = vec![
            self.toggle_row(
                k,
                "Monitoring",
                "Watch for remote access while Sauron runs.".into(),
                self.c.monitoring,
                Switch::Monitoring,
            ),
            self.toggle_row(
                k,
                "Show alert dialogs",
                "Open a dialog for each new sign of being watched.".into(),
                self.c.auto_alert_modal,
                Switch::Alerts,
            ),
            self.toggle_row(
                k,
                "Camera and microphone alerts",
                "Warn when the camera or microphone turns on, even if its light stays off. You can leave it running.".into(),
                self.c.device_alerts,
                Switch::Devices,
            ),
            self.toggle_row(
                k,
                "Screenshot alerts",
                if self.screenshots_unavailable {
                    "Not available on this desktop (needs X11 with RECORD).".into()
                } else {
                    "Warn when a program takes a picture of your screen. X11 can't block screenshots, so Sauron tells you instead.".into()
                },
                self.c.screenshot_alerts,
                Switch::Screenshots,
            ),
        ];
        vec![
            ("Security level", vec![self.level_row(k)]),
            ("Detectors", self.detector_rows(k)),
            ("Ignored connections", self.ignore_rows(k)),
            ("Custom TCP ports", self.port_rows(k)),
            ("Alerts", alerts),
        ]
    }

    /// The security level, which sets several switches at once.
    fn level_row(&self, k: Colors) -> El<'_> {
        let preset_text = match self.c.preset {
            SecurityPreset::Relaxed => "Watches everything; activity feed only, no alert dialogs.",
            SecurityPreset::Normal => {
                "Alerts for SSH, VNC, remote tools, logins and other accounts."
            }
            SecurityPreset::Strict => "The same as Normal: every detector, with alert dialogs.",
            SecurityPreset::Custom => "Your own mix of detectors.",
        };
        let stack_preset = self.stack(segmented_width(
            &SecurityPreset::ALL.map(SecurityPreset::label),
        ));
        let preset = segmented(
            k,
            SecurityPreset::ALL
                .into_iter()
                .map(|p| (p.label(), Msg::Preset(p), self.c.preset == p))
                .collect(),
            self.slid("preset"),
            stack_preset.then_some(self.settings_row_width()),
        );
        setting_wide(
            k,
            "Security level",
            Some(preset_text.into()),
            preset,
            stack_preset,
        )
    }

    /// A switch for each thing Sauron looks for.
    fn detector_rows(&self, k: Colors) -> Vec<El<'_>> {
        vec![
            self.toggle_row(
                k,
                "Remote desktop (VNC)",
                "Ports 5900–5999, reverse 5500, and wherever a server was moved.".into(),
                self.c.watch_vnc,
                Switch::Vnc,
            ),
            self.toggle_row(
                k,
                "Ask unknown ports",
                "Connects once to a new listening port to see if it is VNC. Its owner may see that."
                    .into(),
                self.c.vnc_ask_ports,
                Switch::AskPorts,
            ),
            self.toggle_row(
                k,
                "SSH",
                "Port 22, for remote shells.".into(),
                self.c.watch_ssh,
                Switch::Ssh,
            ),
            self.toggle_row(
                k,
                "Remote tools",
                "AnyDesk, RustDesk, TeamViewer, NoMachine and 42's own services.".into(),
                self.c.watch_tools,
                Switch::Tools,
            ),
            self.toggle_row(
                k,
                "Sessions",
                "Remote logins and other accounts on this post.".into(),
                self.c.watch_sessions,
                Switch::Sessions,
            ),
            self.toggle_row(
                k,
                "Programs",
                "Screen-sharing and other suspicious programs.".into(),
                self.c.watch_processes,
                Switch::Processes,
            ),
        ]
    }

    /// The connections logged without alerts, and the fields to add one.
    fn ignore_rows(&self, k: Colors) -> Vec<El<'_>> {
        let mut rows = vec![
            self.toggle_row(
                k,
                "GitHub SSH",
                "Keep outgoing SSH to GitHub in logs without popups or notifications.".into(),
                self.c.allow_github_ssh,
                Switch::GitHubSsh,
            ),
            self.toggle_row(
                k,
                "42-CRC telemetry (10.23.1.31)",
                "Keep routine school telemetry in logs without popups or notifications.".into(),
                self.c.allow_crc_telemetry,
                Switch::CrcTelemetry,
            ),
            self.toggle_row(
                k,
                "Bocal (10.23.0.0/16)",
                "Keep routine campus Bocal SSH, sessions, and checks in logs without alerts."
                    .into(),
                self.c.allow_bocal,
                Switch::Bocal,
            ),
        ];
        for (target, name) in &self.c.ignored_hosts {
            rows.push(setting(
                k,
                target,
                Some(format!("{name} · logged silently")),
                btn(
                    k,
                    Btn::Plain,
                    Some(Icon::X),
                    "",
                    Some(Msg::DropIgnoreRule(target.clone())),
                )
                .padding([2, 4])
                .into(),
            ));
        }
        rows.push(
            row![
                field(k, "IP or subnet (e.g. 10.23.1.3)", &self.ignore_host)
                    .on_input(Msg::IgnoreHost)
                    .on_submit(Msg::SaveIgnoreRule),
                field(k, "Label (e.g. School server)", &self.ignore_label)
                    .on_input(Msg::IgnoreLabel)
                    .on_submit(Msg::SaveIgnoreRule),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "Ignore",
                    Some(Msg::SaveIgnoreRule)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 12])
            .into(),
        );
        rows
    }

    /// The ports of one's own to watch, and the fields to add one.
    fn port_rows(&self, k: Colors) -> Vec<El<'_>> {
        let mut rows = Vec::new();
        for (port, name) in &self.c.custom_ports {
            rows.push(setting(
                k,
                &format!("Port {port}"),
                Some(name.clone()),
                btn(k, Btn::Plain, Some(Icon::X), "", Some(Msg::DropRule(*port)))
                    .padding([2, 4])
                    .into(),
            ));
        }
        rows.push(
            row![
                field(k, "Port", &self.rule_port)
                    .on_input(Msg::RulePort)
                    .on_submit(Msg::SaveRule)
                    .width(80),
                field(k, "Label, like Lab display", &self.rule_label)
                    .on_input(Msg::RuleLabel)
                    .on_submit(Msg::SaveRule),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "Add port",
                    Some(Msg::SaveRule)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 12])
            .into(),
        );
        rows
    }
}
