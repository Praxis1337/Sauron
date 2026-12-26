//! Settings: the protection switches and presets, port and ignore rules,
//! theme and accent, and pinning Sauron to the dock.

use super::super::{off_runtime_result, types::section, App, Msg, Switch};
use iced::Task;
use sauron::{
    cli::Tab,
    config::{Config, SecurityPreset, ThemeMode},
};
use std::time::Instant;

impl App {
    /// The Settings page's switches, rules and appearance choices.
    pub(super) fn handle_settings(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            // Kept as typed: checked when saved, never changed under the
            // person's fingers.
            Msg::RulePort(v) => self.rule_port = v,
            Msg::RuleLabel(v) => self.rule_label = v,
            Msg::IgnoreHost(v) => self.ignore_host = v,
            Msg::IgnoreLabel(v) => self.ignore_label = v,
            // Refused, the draft stays as typed to be corrected.
            Msg::SaveRule => {
                let Some(port) = port_number(&self.rule_port) else {
                    self.notice = "The port must be a whole number from 1 to 65535.".into();
                    return Task::none();
                };
                if !Config::valid_port_label(&self.rule_label) {
                    self.notice = "Enter a label of up to 128 bytes.".into();
                    return Task::none();
                }
                // The number itself: "0080" is port 80.
                if self.c.custom_ports.contains_key(&port) {
                    self.notice = format!("Port {port} already exists.");
                    return Task::none();
                }
                self.c
                    .custom_ports
                    .insert(port, self.rule_label.trim().to_string());
                self.rule_port.clear();
                self.rule_label.clear();
                self.save();
            }
            Msg::DropRule(port) => {
                self.c.custom_ports.remove(&port);
                self.save();
            }
            Msg::SaveIgnoreRule => {
                if let Some(target) =
                    sauron::config::Config::normalize_ignore_target(&self.ignore_host)
                {
                    let lbl = self.ignore_label.trim();
                    let label = if lbl.is_empty() {
                        target.clone()
                    } else if sauron::config::Config::valid_port_label(lbl) {
                        lbl.to_string()
                    } else {
                        self.notice = "Label must be up to 128 characters on one line.".into();
                        return Task::none();
                    };
                    self.c.ignored_hosts.insert(target, label);
                    self.ignore_host.clear();
                    self.ignore_label.clear();
                    self.notice.clear();
                    self.save();
                    return Task::none();
                }
                self.notice =
                    "Enter a valid IP address (e.g. 10.23.1.3) or subnet (e.g. 10.23.1.0/24)."
                        .into();
            }
            Msg::DropIgnoreRule(target) => {
                self.c.ignored_hosts.remove(&target);
                self.save();
            }
            Msg::Toggle(key, v) => {
                self.flipped = Some((format!("{key:?}"), Instant::now()));
                if matches!(key, Switch::Monitoring | Switch::Sessions) {
                    self.session_generation += 1;
                    self.sessions.clear();
                    self.sessions_unavailable = false;
                }
                if matches!(key, Switch::Monitoring | Switch::Processes) {
                    self.process_generation += 1;
                    self.sharers.clear();
                    self.processes_unavailable = false;
                    self.processes_hidden = false;
                }
                match key {
                    Switch::Sessions => self.c.watch_sessions = v,
                    Switch::Monitoring => {
                        self.c.monitoring = v;
                        // Nothing watches now: don't keep showing what was seen.
                        if !v {
                            self.forget_devices_seen();
                            self.screenshots_unavailable = false;
                        }
                        self.reset_watch();
                        self.pending.clear();
                        self.save();
                        return Task::none();
                    }
                    Switch::Vnc => self.c.watch_vnc = v,
                    Switch::Ssh => self.c.watch_ssh = v,
                    Switch::GitHubSsh => self.c.allow_github_ssh = v,
                    Switch::CrcTelemetry => self.c.allow_crc_telemetry = v,
                    Switch::Bocal => self.c.allow_bocal = v,
                    Switch::Tools => self.c.watch_tools = v,
                    Switch::Processes => self.c.watch_processes = v,
                    Switch::Alerts => self.c.auto_alert_modal = v,
                    Switch::Screenshots => {
                        self.c.screenshot_alerts = v;
                        self.screenshots_unavailable = false;
                    }
                    Switch::Devices => {
                        self.c.device_alerts = v;
                        self.forget_devices_seen();
                    }
                    Switch::ShareHideUser => {
                        self.c.share_hide_user = v;
                        self.share.send_cmd(sauron::share::ShareCmd::SetHideUser(v));
                        self.save();
                        return Task::none();
                    }
                    Switch::ShareAutoAccept => {
                        self.c.share_auto_accept = v;
                        self.save();
                        return Task::none();
                    }
                    Switch::DevBuilds => {
                        let was_dev = self.c.update_channel == sauron::updates::Channel::Dev;
                        let confirmed = std::mem::take(&mut self.confirm_dev_builds);
                        if v == was_dev || (v && !confirmed) {
                            return Task::none();
                        }
                        let before = usize::from(was_dev);
                        self.segment_moved = Some(("channel", before, Instant::now()));
                        self.c.update_channel = if v {
                            sauron::updates::Channel::Dev
                        } else {
                            sauron::updates::Channel::Stable
                        };
                        self.save();
                        // What was found on the other channel no longer applies.
                        self.update_release = None;
                        self.update_banner = None;
                        self.update_skipped = None;
                        self.update_status.clear();
                        self.update_checked_at = None;
                        self.update_prompt = false;
                        self.close_update_card();
                        sauron::updates::forget_ready();
                        if self.update_busy {
                            self.update_door.cancel();
                        }
                        if sauron::updates::is_released() {
                            return self.update(Msg::CheckUpdates);
                        }
                        return Task::none();
                    }
                    Switch::AutoUpdate => {
                        self.c.auto_update = v;
                        self.save();
                        return Task::none();
                    }
                    Switch::ReduceMotion => {
                        // Once flipped, it's the person's choice: GNOME's no
                        // longer decides. The island follows in sync_clock.
                        self.c.reduce_motion = Some(v);
                        self.save();
                        return Task::none();
                    }
                    Switch::StartAtLogin => {
                        self.c.start_at_login = v;
                        self.save();
                        if sauron::updates::is_released() {
                            let home = self.p.home_dir.clone();
                            let _ = std::thread::Builder::new()
                                .name(sauron::THREAD_NAME.into())
                                .spawn(move || {
                                    let _ = sauron::desktop::set_autostart(&home, v);
                                });
                        }
                        return Task::none();
                    }
                };
                self.c.sync_preset_from_toggles();
                self.save();
                if !self.c.auto_alert_modal {
                    self.pending.clear()
                }
            }
            Msg::Preset(p) => {
                // The same order as the preset buttons in view/settings.rs.
                const ORDER: [SecurityPreset; 4] = [
                    SecurityPreset::Relaxed,
                    SecurityPreset::Normal,
                    SecurityPreset::Strict,
                    SecurityPreset::Custom,
                ];
                let before = ORDER.iter().position(|x| *x == self.c.preset).unwrap_or(0);
                self.segment_moved = Some(("preset", before, Instant::now()));
                self.preset_changed = Some((self.c.clone(), Instant::now()));
                self.c.apply_preset(p);
                self.save();
                if !self.c.auto_alert_modal {
                    self.pending.clear()
                }
            }
            Msg::StatusSettings => {
                self.modal = None;
                let task = self.update(Msg::Tab(Tab::Settings));
                // Every area's switches are in Protection.
                self.settings_section = section::PROTECTION;
                return task;
            }
            Msg::SetAccent(accent) => {
                self.c.accent = accent;
                crate::theme::set_accent(accent);
                self.save();
            }
            Msg::SetTheme(mode) => {
                // The same order as the theme buttons in view/settings.rs.
                let before = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
                    .iter()
                    .position(|x| *x == self.c.theme)
                    .unwrap_or(0);
                self.segment_moved = Some(("theme", before, Instant::now()));
                // System: GNOME's look, kept current in the background.
                self.c.theme = mode;
                self.save();
            }
            Msg::PinFavoriteAndStartup => {
                if !sauron::updates::is_released() {
                    self.notice =
                        "Pinning and Start at login are available in released builds only.".into();
                    return Task::none();
                }
                let home = self.p.home_dir.clone();
                return Task::perform(
                    off_runtime_result("pin favorite and startup", move || {
                        sauron::desktop::pin_and_enable_startup(&home)
                    }),
                    Msg::FavoriteAndStartupDone,
                );
            }
            Msg::FavoriteAndStartupDone(res) => match res {
                Ok(msg) => {
                    self.c.start_at_login = true;
                    self.c.favorite_added = true;
                    self.save();
                    self.notice = msg;
                }
                Err(msg) => {
                    self.notice = msg;
                }
            },
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Forget the camera and microphone seen in use, once nothing watches
    /// them.
    fn forget_devices_seen(&mut self) {
        self.camera_in_use = false;
        self.microphone_in_use = false;
        self.own_camera_use = false;
    }
}

/// A port typed in Settings: digits only (spaces around allowed), 1–65535.
fn port_number(typed: &str) -> Option<u16> {
    let digits = typed.trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u16>().ok().filter(|port| *port != 0)
}
