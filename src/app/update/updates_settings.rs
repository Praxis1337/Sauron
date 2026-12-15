use super::super::{
    check_updates, off_runtime_result, on_window, prepare_banner, system_theme, App, Modal, Msg,
    Switch,
};
use iced::Task;
use sauron::{
    cli::Tab,
    config::{Config, SecurityPreset, ThemeMode},
    vault::{self},
};
use std::time::Instant;

impl App {
    pub(super) fn handle_updates_settings(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::AskDevBuilds => {
                self.confirm_dev_builds = self.c.update_channel == sauron::updates::Channel::Stable;
            }
            Msg::CheckUpdates => {
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_failed = None;
                self.update_anim_at = Instant::now();
                self.update_checking = true;
                self.update_release = None;
                self.update_banner = None;
                self.update_status = "Checking for updates…".into();
                return check_updates(false, self.c.update_channel);
            }
            Msg::ShowUpdates => {
                self.open(Modal::Update);
                // Nothing known yet: look right away.
                if self.update_release.is_none() && self.update_status.is_empty() {
                    return self.update(Msg::CheckUpdates);
                }
            }
            Msg::AutoCheckUpdates => {
                // Never interrupt a manual check or an install in progress.
                if self.update_busy || self.update_checking {
                    return Task::none();
                }
                self.update_checking = true;
                return check_updates(true, self.c.update_channel);
            }
            Msg::UpdatesChecked(auto, channel, result) => {
                self.update_checking = false;
                if channel != self.c.update_channel {
                    return self.update(Msg::CheckUpdates);
                }
                self.update_anim_at = Instant::now();
                if let Err(error) = &result {
                    if !auto {
                        self.update_failed = Some(error.clone());
                    }
                }
                if result.is_ok() {
                    self.update_checked_at = Some(Instant::now());
                }
                match result {
                    Ok(Some(release)) => {
                        self.update_status = format!("Version {} is available", release.version);
                        let ask = !auto || self.update_skipped != Some(release.build);
                        self.update_banner = release.banner.as_deref().and_then(prepare_banner);
                        self.update_release = Some(release);
                        if ask {
                            if self.modal.is_none() {
                                self.open(Modal::Update);
                            } else if !matches!(self.modal, Some(Modal::Update)) {
                                self.update_prompt = true;
                            }
                        }
                    }
                    Ok(None) => {
                        self.update_release = None;
                        self.update_banner = None;
                        self.update_status = "Up to date".into();
                    }
                    // Background checks fail quietly (offline, local build…).
                    Err(error) if !auto => self.update_status = error,
                    Err(_) => {}
                }
            }
            Msg::UpdateLater => {
                if !self.update_busy {
                    self.update_skipped = self.update_release.as_ref().map(|r| r.build);
                    return self.update(Msg::Close);
                }
            }
            Msg::DownloadUpdate => {
                if self.busy || self.installing_helper || self.update_busy || self.update_checking {
                    return Task::none();
                }
                if let Some(release) = self.update_release.clone() {
                    self.update_busy = true;
                    self.update_failed = None;
                    self.update_anim_at = Instant::now();
                    self.update_status = "Downloading and checking the signature…".into();
                    let stage = std::sync::Arc::clone(&self.update_stage);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                sauron::updates::install_and_restart_with(&release, &stage)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::UpdateDownloaded,
                    );
                }
            }
            Msg::UpdateDownloaded(result) => {
                self.update_busy = false;
                self.update_anim_at = Instant::now();
                if let Err(error) = &result {
                    self.update_failed = Some(error.clone());
                }
                self.update_status = match result {
                    Ok(()) => {
                        // The same saving as quitting: the new copy starts
                        // from what's on disk.
                        self.flush_before_exit();
                        return on_window(iced::window::close);
                    }
                    Err(error) => error,
                };
            }
            // Kept as typed: checked when saved, never changed under the
            // person's fingers.
            Msg::RulePort(v) => self.rule_port = v,
            Msg::RuleLabel(v) => self.rule_label = v,
            Msg::IgnoreHost(v) => self.ignore_host = v,
            Msg::IgnoreLabel(v) => self.ignore_label = v,
            Msg::InstallGocryptfs => {
                if self.installing_helper || self.update_busy {
                    return Task::none();
                }
                if vault::gocryptfs_path(&self.p).is_ok() {
                    self.helper_ready = true;
                    self.directory_setup();
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = false;
                // A check still running from before is out of date now.
                self.helper_check += 1;
                self.helper_status = "Downloading and checking gocryptfs…".into();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::install_gocryptfs(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::GocryptfsInstalled,
                );
            }
            Msg::UpdateGocryptfs => {
                if self.installing_helper || self.update_busy || self.busy {
                    return Task::none();
                }
                self.installing_helper = true;
                self.helper_updating = true;
                self.helper_check += 1;
                self.helper_status = "Updating gocryptfs…".into();
                let paths = self.p.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || vault::install_gocryptfs(&paths))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Msg::GocryptfsInstalled,
                );
            }
            Msg::GocryptfsInstalled(result) => {
                let updating = std::mem::take(&mut self.helper_updating);
                self.installing_helper = false;
                match result {
                    Ok(message) => {
                        self.helper_ready = true;
                        self.helper_status = message;
                        if !updating {
                            if self.modal.is_some() {
                                self.setup_pending = true;
                            } else {
                                self.directory_setup();
                            }
                        }
                        return self.check_gocryptfs();
                    }
                    Err(e) => {
                        self.helper_ready = vault::gocryptfs_path(&self.p).is_ok();
                        let verb = if updating { "Update" } else { "Installation" };
                        self.helper_status = format!("{verb} failed: {e}");
                    }
                }
            }
            Msg::GocryptfsChecked(check, status) => {
                if self.installing_helper || check != self.helper_check {
                    return Task::none();
                }
                let min = vault::MIN_GOCRYPTFS_VERSION;
                let min_str = format!("{}.{}.{}", min.0, min.1, min.2);
                self.helper_refused = None;
                match status {
                    vault::GocryptfsStatus::Ready {
                        path,
                        version,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = false;
                        self.helper_version = version;
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match (version, update_available) {
                            (Some(v), Some(next)) => {
                                format!("gocryptfs {v} · {next} available ({})", path.display())
                            }
                            (Some(v), None) => format!("gocryptfs {v} · {}", path.display()),
                            (None, _) => format!("Using {}", path.display()),
                        };
                    }
                    vault::GocryptfsStatus::Unreadable {
                        path,
                        error,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "Couldn't read the gocryptfs version ({error}) · {next} available · {}",
                                path.display()
                            ),
                            None => format!(
                                "Couldn't read the gocryptfs version ({error}) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Outdated {
                        path,
                        version,
                        update_available,
                    } => {
                        self.helper_ready = true;
                        self.helper_outdated = true;
                        self.helper_version = Some(version);
                        self.helper_update = update_available;
                        self.helper_can_install = update_available.is_some();
                        self.helper_status = match update_available {
                            Some(next) => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended; {next} available)"
                            ),
                            None => format!(
                                "gocryptfs {version} is outdated ({min_str}+ recommended) · {}",
                                path.display()
                            ),
                        };
                    }
                    vault::GocryptfsStatus::Refused {
                        reason,
                        can_install,
                    } => {
                        self.helper_ready = false;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = None;
                        self.helper_can_install = can_install;
                        self.helper_status = reason.clone();
                        self.helper_refused = Some(reason.clone());
                        self.log("gocryptfs_refused", &reason);
                    }
                    vault::GocryptfsStatus::Missing {
                        reason,
                        can_install,
                    } => {
                        self.helper_ready = false;
                        self.helper_outdated = false;
                        self.helper_version = None;
                        self.helper_update = None;
                        self.helper_can_install = can_install;
                        self.helper_status = reason;
                    }
                }
            }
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
                            self.camera_in_use = false;
                            self.microphone_in_use = false;
                            self.own_camera_use = false;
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
                        self.camera_in_use = false;
                        self.microphone_in_use = false;
                        self.own_camera_use = false;
                    }
                    Switch::Glass => {
                        self.c.ui.glass = v;
                        self.save();
                        if v {
                            return super::super::helpers::raw_window();
                        }
                        self.acrylic = None;
                        return Task::none();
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
                        if sauron::updates::is_released() {
                            return self.update(Msg::CheckUpdates);
                        }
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
                self.settings_section = 1;
                return task;
            }
            Msg::GlassStrength(v) => {
                self.c.ui.glass_strength = v.min(100);
                // Saved once the slider rests.
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::SetAccent(accent) => {
                self.c.accent = accent;
                crate::theme::set_accent(accent);
                self.save();
            }
            Msg::SetTheme(mode) => {
                let before = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
                    .iter()
                    .position(|x| *x == self.c.theme)
                    .unwrap_or(0);
                self.segment_moved = Some(("theme", before, Instant::now()));
                self.c.theme = mode;
                if mode == ThemeMode::System {
                    self.system_theme = system_theme();
                }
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
}

/// A port typed in Settings: digits only (spaces around allowed), 1–65535.
fn port_number(typed: &str) -> Option<u16> {
    let digits = typed.trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u16>().ok().filter(|port| *port != 0)
}
