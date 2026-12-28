//! Writing settings.ini: every key in a fixed order.

use super::{Config, ConfigError, SETTINGS_VERSION};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;

impl Config {
    pub(super) fn serialize_ini_bytes(&self) -> Result<Vec<u8>, ConfigError> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(b"[Settings]\n");
        let _ = writeln!(out, "settings_version={SETTINGS_VERSION}");
        let _ = writeln!(out, "preset={}", self.preset.as_ini_str());
        let _ = writeln!(out, "theme={}", self.theme.as_ini_str());
        let _ = writeln!(out, "accent={}", self.accent.as_ini_str());
        if let Some(v) = self.reduce_motion {
            let _ = writeln!(out, "reduce_motion={v}");
        }
        let _ = writeln!(out, "monitoring={}", self.monitoring);
        let _ = writeln!(out, "watch_sessions={}", self.watch_sessions);
        for (port, label) in &self.custom_ports {
            if *port == 0 || !Self::valid_port_label(label) {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid custom port rule".into(),
                });
            }
            let _ = writeln!(out, "port_rule={port} {label}");
        }
        let _ = writeln!(out, "watch_vnc={}", self.watch_vnc);
        let _ = writeln!(out, "watch_ssh={}", self.watch_ssh);
        let _ = writeln!(out, "allow_github_ssh={}", self.allow_github_ssh);
        let _ = writeln!(out, "allow_crc_telemetry={}", self.allow_crc_telemetry);
        let _ = writeln!(out, "allow_bocal={}", self.allow_bocal);
        for (target, label) in &self.ignored_hosts {
            let Some(norm) = Self::normalize_ignore_target(target) else {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid ignore rule".into(),
                });
            };
            if !Self::valid_port_label(label) {
                return Err(ConfigError::Parse {
                    line: 0,
                    message: "invalid ignore rule".into(),
                });
            }
            let _ = writeln!(out, "ignore_rule={norm} {label}");
        }
        let _ = writeln!(out, "watch_tools={}", self.watch_tools);
        let _ = writeln!(out, "watch_processes={}", self.watch_processes);
        let _ = writeln!(out, "screenshot_alerts={}", self.screenshot_alerts);
        let _ = writeln!(out, "device_alerts={}", self.device_alerts);
        let _ = writeln!(out, "browser_intro_seen={}", self.browser_intro_seen);
        let _ = writeln!(out, "welcome_seen={}", self.welcome_seen);
        let _ = writeln!(out, "beta_intro_seen={}", self.beta_intro_revision > 0);
        let _ = writeln!(out, "beta_intro_revision={}", self.beta_intro_revision);
        let _ = writeln!(out, "new_marks_revision={}", self.new_marks_revision);
        let _ = writeln!(out, "new_marks_seen={}", self.new_marks_seen);
        let _ = writeln!(out, "news_revision={}", self.news_revision);
        let _ = writeln!(out, "notice_accepted={}", self.notice_accepted);
        let _ = writeln!(out, "start_at_login={}", self.start_at_login);
        let _ = writeln!(out, "favorite_added={}", self.favorite_added);
        let _ = writeln!(out, "update_channel={}", self.update_channel.name());
        // A folder that can't be written here is left out: it must not keep
        // the other settings from being saved.
        if let Some(s) = self
            .share_save_dir
            .as_ref()
            .and_then(|v| v.to_str())
            .filter(|v| Self::valid_abs_path(v).is_ok())
        {
            let _ = writeln!(out, "share_save_dir={s}");
        }
        if let Some(s) = self
            .focus_vault
            .as_ref()
            .and_then(|v| v.to_str())
            .filter(|v| Self::valid_abs_path(v).is_ok())
        {
            let _ = writeln!(out, "focus_vault={s}");
        }
        let _ = writeln!(
            out,
            "focus_sprint_min={}",
            crate::focus::clamp_sprint_min(self.focus_sprint_min)
        );
        let _ = writeln!(
            out,
            "focus_pomo_work_min={}",
            crate::focus::clamp_pomo_work_min(self.focus_pomo_work_min)
        );
        let _ = writeln!(
            out,
            "focus_pomo_break_min={}",
            crate::focus::clamp_pomo_break_min(self.focus_pomo_break_min)
        );
        let _ = writeln!(out, "share_hide_user={}", self.share_hide_user);
        let _ = writeln!(out, "share_auto_accept={}", self.share_auto_accept);
        let _ = writeln!(out, "share_encrypt_vault={}", self.share_encrypt_vault);
        let _ = writeln!(out, "week_start={}", Self::weekday_ini_str(self.week_start));
        let _ = writeln!(out, "logtime_setup_seen={}", self.logtime_setup_seen);
        let _ = writeln!(out, "credits_seen={}", self.credits_seen);
        let _ = writeln!(out, "face_again_dismissed={}", self.face_again_dismissed);
        self.desktop_clock.write(&mut out);
        let (win_w, win_h) = self.ui.clamped_window_size();
        let _ = writeln!(out, "window_width={}", win_w as u32);
        let _ = writeln!(out, "window_height={}", win_h as u32);
        if let Some(home) = &self.ui.home {
            let _ = writeln!(out, "home_layout={}", home.to_ini());
        }
        if let Some((cols, home)) = &self.ui.home_large {
            let _ = writeln!(out, "home_layout_large={cols} {}", home.to_ini());
        }
        if let Some(pins) = &self.ui.sidebar_pins {
            let _ = writeln!(out, "sidebar_pins={}", crate::sidebar::pins_to_ini(pins));
        }
        if !self.ui.sidebar_collapsed.is_empty() {
            let _ = writeln!(
                out,
                "sidebar_collapsed={}",
                crate::sidebar::sections_to_ini(&self.ui.sidebar_collapsed)
            );
        }
        if self.ui.sidebar_icons {
            out.extend_from_slice(b"sidebar_icons=true\n");
        }
        if !self.ui.sidebar_seen.is_empty() {
            let _ = writeln!(out, "sidebar_seen={}", self.ui.sidebar_seen.join(","));
        }
        let _ = writeln!(out, "eye_dim_enabled={}", self.eye_comfort.dim_enabled);
        let _ = writeln!(out, "eye_dim_level={}", self.eye_comfort.dim_level.min(100));
        let _ = writeln!(out, "eye_tint={}", self.eye_comfort.tint.as_ini_str());
        let _ = writeln!(
            out,
            "eye_tint_strength={}",
            self.eye_comfort.tint_strength.min(100)
        );
        let _ = writeln!(
            out,
            "eye_reminder_enabled={}",
            self.eye_comfort.reminder_enabled
        );
        let _ = writeln!(
            out,
            "eye_interval_mins={}",
            crate::eye_comfort::normalize_interval(self.eye_comfort.interval_mins)
        );
        let log = self
            .vnc_log
            .to_str()
            .filter(|v| Self::valid_vnc_log(v).is_ok())
            .ok_or_else(|| {
                ConfigError::InvalidPath("vnc_log must be an absolute path on one line".into())
            })?;
        let _ = writeln!(out, "vnc_log={log}");
        let _ = writeln!(out, "auto_alert_modal={}", self.auto_alert_modal);
        out.extend_from_slice(b"encrypt_dirs=");

        let mut first = true;
        for dir in &self.encrypt_dirs {
            let bytes = dir.as_os_str().as_bytes();
            if bytes.is_empty() {
                continue;
            }
            if bytes
                .iter()
                .any(|&b| b == b'\0' || b == b'\n' || b == b'\r')
            {
                return Err(ConfigError::InvalidPath(
                    "encrypt_dirs entry contains forbidden control character (\\0, \\n, or \\r)"
                        .to_string(),
                ));
            }
            if !first {
                out.push(b';');
            }
            first = false;
            for &b in bytes {
                match b {
                    b'\\' => out.extend_from_slice(b"\\\\"),
                    b';' => out.extend_from_slice(b"\\;"),
                    _ => out.push(b),
                }
            }
        }
        out.push(b'\n');
        Ok(out)
    }
}
