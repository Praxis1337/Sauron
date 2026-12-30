//! Reading settings.ini: every key, lenient loading that keeps what it
//! can, and the migrations between settings versions.

use super::storage::{parse_bool, parse_encrypt_dirs, parse_preset, parse_theme, trim_ascii_bytes};
use super::{Accent, ClockPrefs, Config, ConfigError, SecurityPreset, ThemeMode};
use std::path::PathBuf;

impl Config {
    pub(super) fn parse_ini_bytes(raw: &[u8]) -> Result<Self, ConfigError> {
        Self::parse_ini_bytes_inner(raw, false).map(|(cfg, _, _)| cfg)
    }

    pub(super) fn parse_ini_bytes_inner(
        raw: &[u8],
        lenient: bool,
    ) -> Result<(Self, Vec<String>, bool), ConfigError> {
        let content = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);

        let mut warnings = Vec::new();
        let mut parsed_preset: Option<SecurityPreset> = None;
        let mut monitoring = true;
        let mut watch_sessions = true;
        let mut custom_ports = std::collections::BTreeMap::new();
        let mut parsed_theme: Option<ThemeMode> = None;
        let mut parsed_accent: Option<Accent> = None;
        let mut parsed_watch_vnc: Option<bool> = None;
        let mut parsed_vnc_ask_ports: Option<bool> = None;
        let mut settings_version: u32 = 1;
        let mut parsed_watch_ssh: Option<bool> = None;
        let mut parsed_allow_github_ssh: Option<bool> = None;
        let mut parsed_allow_crc_telemetry: Option<bool> = None;
        let mut parsed_allow_bocal: Option<bool> = None;
        let mut ignored_hosts = std::collections::BTreeMap::new();
        let mut parsed_auto_alert_modal: Option<bool> = None;
        let mut parsed_watch_tools: Option<bool> = None;
        let mut parsed_watch_processes: Option<bool> = None;
        let mut parsed_screenshot_alerts: Option<bool> = None;
        let mut parsed_device_alerts: Option<bool> = None;
        let mut parsed_browser_intro_seen: Option<bool> = None;
        let mut parsed_eye_slider_seen: Option<bool> = None;
        let mut parsed_welcome_seen: Option<bool> = None;
        let mut legacy_beta_intro_seen = false;
        let mut beta_intro_revision = None;
        let mut new_marks: (Option<u32>, Option<u32>) = (None, None);
        let mut parsed_notice_accepted: Option<bool> = None;
        let mut parsed_start_at_login: Option<bool> = None;
        let mut parsed_favorite_added: Option<bool> = None;
        let mut parsed_update_channel: Option<crate::updates::Channel> = None;
        let mut parsed_share_save_dir: Option<PathBuf> = None;
        let mut parsed_focus_vault: Option<PathBuf> = None;
        let mut parsed_focus_sprint_min: Option<u32> = None;
        let mut parsed_focus_pomo_work_min: Option<u32> = None;
        let mut parsed_focus_pomo_break_min: Option<u32> = None;
        let mut parsed_share_hide_user: Option<bool> = None;
        let mut parsed_share_auto_accept: Option<bool> = None;
        let mut parsed_share_encrypt_vault: Option<bool> = None;
        let mut clock = ClockPrefs::default();
        let mut parsed_week_start: Option<u8> = None;
        let mut parsed_logtime_setup_seen: Option<bool> = None;
        let mut parsed_face_again_dismissed: Option<bool> = None;
        let mut news_revision: Option<u32> = None;
        let mut parsed_window_width: Option<u32> = None;
        let mut parsed_window_height: Option<u32> = None;
        let mut parsed_home_layout: Option<crate::home_layout::Layout> = None;
        let mut parsed_home_large: Option<(u8, crate::home_layout::Layout)> = None;
        let mut parsed_sidebar_pins: Option<Vec<crate::cli::Tab>> = None;
        let mut parsed_sidebar_collapsed: Option<Vec<crate::sidebar::Section>> = None;
        let mut parsed_sidebar_icons: Option<bool> = None;
        let mut parsed_sidebar_seen: Option<Vec<String>> = None;
        let mut parsed_eye_dim_enabled: Option<bool> = None;
        let mut parsed_eye_dim_level: Option<u8> = None;
        let mut parsed_eye_dim_before: Option<u8> = None;
        let mut parsed_eye_tint: Option<crate::eye_comfort::EyeTint> = None;
        let mut parsed_eye_tint_strength: Option<u8> = None;
        let mut parsed_eye_reminder_enabled: Option<bool> = None;
        let mut parsed_eye_interval_mins: Option<u16> = None;
        let mut parsed_vnc_log: Option<PathBuf> = None;
        let mut parsed_encrypt_dirs: Option<Vec<PathBuf>> = None;

        for (idx, mut line_bytes) in content.split(|&b| b == b'\n').enumerate() {
            let line_num = idx + 1;
            if let Some(stripped) = line_bytes.strip_suffix(b"\r") {
                line_bytes = stripped;
            }
            let trimmed = trim_ascii_bytes(line_bytes);
            if trimmed.is_empty() || trimmed.starts_with(b"#") || trimmed.starts_with(b";") {
                continue;
            }
            if trimmed.starts_with(b"[") && trimmed.ends_with(b"]") {
                continue;
            }

            let Some(eq_pos) = trimmed.iter().position(|&b| b == b'=') else {
                let err = ConfigError::Parse {
                    line: line_num,
                    message: "expected key=value pair".to_string(),
                };
                if lenient {
                    warnings.push(format!("{err}; skipping line"));
                    continue;
                }
                return Err(err);
            };

            let key_bytes = trim_ascii_bytes(&trimmed[..eq_pos]);
            let val_bytes = &trimmed[eq_pos + 1..];

            let Ok(key_str) = std::str::from_utf8(key_bytes) else {
                // Unknown non-UTF-8 key: ignore gracefully.
                continue;
            };
            let key = key_str.to_ascii_lowercase();

            match key.as_str() {
                "settings_version" => {
                    settings_version = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1);
                }
                "preset" => match parse_preset(val_bytes, line_num) {
                    Ok(v) => parsed_preset = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default preset")),
                    Err(err) => return Err(err),
                },
                "monitoring" => match parse_bool(val_bytes, line_num) {
                    Ok(value) => monitoring = value,
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "watch_sessions" => match parse_bool(val_bytes, line_num) {
                    Ok(value) => watch_sessions = value,
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "port_rule" => {
                    let rule = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.split_once(' '))
                        .and_then(|(port, label)| Some((port.parse::<u16>().ok()?, label.trim())))
                        .filter(|(port, label)| *port > 0 && Self::valid_port_label(label));
                    if let Some((port, label)) = rule {
                        custom_ports.insert(port, label.to_string());
                    } else {
                        let err = ConfigError::Parse {
                            line: line_num,
                            message: "invalid port rule".into(),
                        };
                        if lenient {
                            warnings.push(err.to_string());
                        } else {
                            return Err(err);
                        }
                    }
                }
                // An unknown colour falls back to the default quietly.
                "accent" => {
                    parsed_accent = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(Accent::from_name)
                }
                "theme" => match parse_theme(val_bytes, line_num) {
                    Ok(v) => parsed_theme = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default theme")),
                    Err(err) => return Err(err),
                },
                "watch_vnc" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_vnc = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default watch_vnc")),
                    Err(err) => return Err(err),
                },
                "vnc_ask_ports" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_vnc_ask_ports = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default vnc_ask_ports"))
                    }
                    Err(err) => return Err(err),
                },
                "watch_ssh" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_ssh = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default watch_ssh")),
                    Err(err) => return Err(err),
                },
                "allow_github_ssh" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_github_ssh = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_github_ssh"))
                    }
                    Err(err) => return Err(err),
                },
                "allow_crc_telemetry" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_crc_telemetry = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_crc_telemetry"))
                    }
                    Err(err) => return Err(err),
                },
                "allow_bocal" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_allow_bocal = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default allow_bocal"))
                    }
                    Err(err) => return Err(err),
                },
                "ignore_rule" => {
                    let rule = std::str::from_utf8(val_bytes)
                        .ok()
                        .map(str::trim)
                        .and_then(|s| match s.split_once(' ') {
                            Some((target, label)) => {
                                let norm = Self::normalize_ignore_target(target)?;
                                let lbl = label.trim();
                                if Self::valid_port_label(lbl) {
                                    Some((norm, lbl.to_string()))
                                } else {
                                    None
                                }
                            }
                            None => {
                                let norm = Self::normalize_ignore_target(s)?;
                                Some((norm.clone(), norm))
                            }
                        });
                    if let Some((target, label)) = rule {
                        ignored_hosts.insert(target, label);
                    } else {
                        let err = ConfigError::Parse {
                            line: line_num,
                            message: "invalid ignore rule".into(),
                        };
                        if lenient {
                            warnings.push(err.to_string());
                        } else {
                            return Err(err);
                        }
                    }
                }
                "watch_tools" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_tools = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default watch_tools"))
                    }
                    Err(err) => return Err(err),
                },
                "browser_intro_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_browser_intro_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default browser_intro_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "eye_slider_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_eye_slider_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default eye_slider_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "welcome_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_welcome_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default welcome_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "beta_intro_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => legacy_beta_intro_seen = v,
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default beta_intro_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "beta_intro_revision" => {
                    beta_intro_revision = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                }
                // Unreadable, the marks simply show once more.
                "new_marks_revision" => {
                    new_marks.0 = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                }
                "new_marks_seen" => {
                    new_marks.1 = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                }
                // Unreadable, the tour simply shows once more.
                "news_revision" => {
                    news_revision = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                }
                "face_again_dismissed" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_face_again_dismissed = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default face_again_dismissed"))
                    }
                    Err(err) => return Err(err),
                },
                "notice_accepted" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_notice_accepted = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default notice_accepted"))
                    }
                    Err(err) => return Err(err),
                },
                "start_at_login" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_start_at_login = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default start_at_login"))
                    }
                    Err(err) => return Err(err),
                },
                "favorite_added" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_favorite_added = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default favorite_added"))
                    }
                    Err(err) => return Err(err),
                },
                "update_channel" => match std::str::from_utf8(val_bytes)
                    .ok()
                    .and_then(|v| crate::updates::Channel::parse(v.trim()))
                {
                    Some(v) => parsed_update_channel = Some(v),
                    None => warnings.push(format!(
                        "line {line_num}: unknown update_channel; using stable"
                    )),
                },
                "share_save_dir" => {
                    let trimmed_val = trim_ascii_bytes(val_bytes);
                    if !trimmed_val.is_empty() {
                        match std::str::from_utf8(trimmed_val)
                            .map_err(|_| "share_save_dir must be UTF-8")
                            .and_then(|v| Self::valid_abs_path(v).map(|_| PathBuf::from(v)))
                            .map_err(|message| ConfigError::Parse {
                                line: line_num,
                                message: message.into(),
                            }) {
                            Ok(v) => parsed_share_save_dir = Some(v),
                            Err(err) if lenient => {
                                warnings.push(format!("{err}; using default share_save_dir"))
                            }
                            Err(err) => return Err(err),
                        }
                    }
                }
                "focus_vault" => {
                    let v = trim_ascii_bytes(val_bytes);
                    if !v.is_empty() {
                        match std::str::from_utf8(v)
                            .ok()
                            .filter(|v| Self::valid_abs_path(v).is_ok())
                        {
                            Some(v) => parsed_focus_vault = Some(PathBuf::from(v)),
                            None => warnings.push(format!(
                                "line {line_num}: invalid focus_vault; keeping Focus notes in Sauron"
                            )),
                        }
                    }
                }
                "focus_sprint_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_sprint_min = Some(crate::focus::clamp_sprint_min(v));
                    }
                }
                "focus_pomo_work_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_pomo_work_min = Some(crate::focus::clamp_pomo_work_min(v));
                    }
                }
                "focus_pomo_break_min" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        parsed_focus_pomo_break_min = Some(crate::focus::clamp_pomo_break_min(v));
                    }
                }
                "share_hide_user" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_hide_user = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_hide_user"))
                    }
                    Err(err) => return Err(err),
                },
                "share_auto_accept" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_auto_accept = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_auto_accept"))
                    }
                    Err(err) => return Err(err),
                },
                "share_encrypt_vault" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_share_encrypt_vault = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default share_encrypt_vault"))
                    }
                    Err(err) => return Err(err),
                },
                k if k.starts_with("clock_") => {
                    if let Err(err) = clock.read(k, val_bytes, line_num) {
                        if !lenient {
                            return Err(err);
                        }
                        warnings.push(format!("{err}; ignoring {k}"));
                    }
                }
                "week_start" => {
                    if let Some(d) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(Self::parse_weekday)
                    {
                        parsed_week_start = Some(d);
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid week_start; using default Monday"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid week_start".into(),
                        });
                    }
                }
                "logtime_setup_seen" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_logtime_setup_seen = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default logtime_setup_seen"))
                    }
                    Err(err) => return Err(err),
                },
                "window_width" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        if v > 0 {
                            parsed_window_width = Some(v);
                        }
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid window_width; using default"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid window_width".into(),
                        });
                    }
                }
                "window_height" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        if v > 0 {
                            parsed_window_height = Some(v);
                        }
                    } else if lenient {
                        warnings.push(format!(
                            "line {line_num}: invalid window_height; using default"
                        ));
                    } else {
                        return Err(ConfigError::Parse {
                            line: line_num,
                            message: "invalid window_height".into(),
                        });
                    }
                }
                // Unreadable, Home is the same in every window.
                "home_layout_large" => {
                    parsed_home_large = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(|v| v.trim().split_once(' '))
                        .and_then(|(cols, l)| {
                            let l = crate::home_layout::Layout::from_ini(l)?;
                            Some((cols.parse().ok()?, l))
                        });
                }
                "home_layout" => {
                    match std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(crate::home_layout::Layout::from_ini)
                    {
                        Some(l) => parsed_home_layout = Some(l),
                        // A layout from a newer Sauron, or a typo: the default
                        // Home is better than refusing the whole file.
                        None => warnings.push(format!(
                            "line {line_num}: invalid home_layout; using the default Home"
                        )),
                    }
                }
                // Names this Sauron doesn't know (a later version's pages)
                // are skipped, never an error.
                "sidebar_pins" => {
                    parsed_sidebar_pins = Some(crate::sidebar::pins_from_ini(
                        &String::from_utf8_lossy(val_bytes),
                    ))
                }
                "sidebar_collapsed" => {
                    parsed_sidebar_collapsed = Some(crate::sidebar::sections_from_ini(
                        &String::from_utf8_lossy(val_bytes),
                    ))
                }
                "sidebar_icons" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_sidebar_icons = Some(v),
                    Err(e) if lenient => warnings.push(e.to_string()),
                    Err(e) => return Err(e),
                },
                "sidebar_seen" => {
                    parsed_sidebar_seen = Some(
                        String::from_utf8_lossy(val_bytes)
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    )
                }
                "eye_dim_enabled" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_eye_dim_enabled = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default eye_dim_enabled"))
                    }
                    Err(err) => return Err(err),
                },
                "eye_dim_level" | "eye_dim" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        // The first is from when the slider went on to darker.
                        if key.as_str() == "eye_dim" {
                            parsed_eye_dim_level = Some(v.min(100));
                        } else {
                            parsed_eye_dim_before = Some(crate::eye_comfort::level_from_before(v));
                        }
                    }
                }
                "eye_tint" => {
                    parsed_eye_tint = std::str::from_utf8(val_bytes)
                        .ok()
                        .and_then(crate::eye_comfort::EyeTint::from_name);
                }
                "eye_tint_strength" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        parsed_eye_tint_strength = Some(v.min(100));
                    }
                }
                "eye_reminder_enabled" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_eye_reminder_enabled = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default eye_reminder_enabled"))
                    }
                    Err(err) => return Err(err),
                },
                "eye_interval_mins" => {
                    if let Some(v) = std::str::from_utf8(trim_ascii_bytes(val_bytes))
                        .ok()
                        .and_then(|s| s.parse::<u16>().ok())
                    {
                        parsed_eye_interval_mins = Some(crate::eye_comfort::normalize_interval(v));
                    }
                }
                "watch_processes" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_watch_processes = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default watch_processes"))
                    }
                    Err(err) => return Err(err),
                },
                "device_alerts" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_device_alerts = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default device_alerts"))
                    }
                    Err(err) => return Err(err),
                },
                "screenshot_alerts" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_screenshot_alerts = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default screenshot_alerts"))
                    }
                    Err(err) => return Err(err),
                },
                "vnc_log" => match std::str::from_utf8(trim_ascii_bytes(val_bytes))
                    .map_err(|_| "vnc_log must be UTF-8")
                    .and_then(|v| Self::valid_vnc_log(v).map(|_| PathBuf::from(v)))
                    .map_err(|message| ConfigError::Parse {
                        line: line_num,
                        message: message.into(),
                    }) {
                    Ok(v) => parsed_vnc_log = Some(v),
                    Err(err) if lenient => warnings.push(format!("{err}; using default vnc_log")),
                    Err(err) => return Err(err),
                },
                "auto_alert_modal" => match parse_bool(val_bytes, line_num) {
                    Ok(v) => parsed_auto_alert_modal = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default auto_alert_modal"))
                    }
                    Err(err) => return Err(err),
                },
                "encrypt_dirs" => match parse_encrypt_dirs(val_bytes, line_num) {
                    Ok(v) => parsed_encrypt_dirs = Some(v),
                    Err(err) if lenient => {
                        warnings.push(format!("{err}; using default encrypt_dirs"))
                    }
                    Err(err) => return Err(err),
                },
                _ => {
                    // Legacy or unknown keys are tolerated and ignored.
                }
            }
        }

        let mut cfg = Self::default();
        if let Some(preset) = parsed_preset {
            if preset != SecurityPreset::Custom {
                cfg.apply_preset(preset);
            }
        }
        cfg.monitoring = monitoring;
        cfg.watch_sessions = watch_sessions;
        cfg.custom_ports = custom_ports;
        if let Some(theme) = parsed_theme {
            cfg.theme = theme;
        }
        if let Some(accent) = parsed_accent {
            cfg.accent = accent;
        }
        // Before version 2 the Normal and Relaxed presets left SSH off, and
        // every file saved that switch. In such a file a preset other than
        // Custom decides it, so SSH turns on.
        let preset_decides =
            settings_version < 2 && parsed_preset.is_some_and(|p| p != SecurityPreset::Custom);
        if let Some(v) = parsed_watch_vnc.filter(|_| !preset_decides) {
            cfg.watch_vnc = v;
        }
        // Its own switch: a file from before it has it on, like a new one.
        if let Some(v) = parsed_vnc_ask_ports {
            cfg.vnc_ask_ports = v;
        }
        if let Some(v) = parsed_watch_ssh.filter(|_| !preset_decides) {
            cfg.watch_ssh = v;
        }
        if let Some(v) = parsed_allow_github_ssh {
            cfg.allow_github_ssh = v;
        }
        if let Some(v) = parsed_allow_crc_telemetry {
            cfg.allow_crc_telemetry = v;
        }
        if let Some(v) = parsed_allow_bocal {
            cfg.allow_bocal = v;
        }
        cfg.ignored_hosts = ignored_hosts;
        if let Some(v) = parsed_auto_alert_modal {
            cfg.auto_alert_modal = v;
        }
        if let Some(v) = parsed_watch_tools.filter(|_| !preset_decides) {
            cfg.watch_tools = v;
        }
        if let Some(v) = parsed_watch_processes {
            cfg.watch_processes = v;
        }
        if let Some(v) = parsed_screenshot_alerts {
            cfg.screenshot_alerts = v;
        }
        if let Some(v) = parsed_device_alerts {
            cfg.device_alerts = v;
        }
        if let Some(v) = parsed_browser_intro_seen {
            cfg.browser_intro_seen = v;
        }
        if let Some(v) = parsed_eye_slider_seen {
            cfg.eye_slider_seen = v;
        }
        if let Some(v) = parsed_welcome_seen {
            cfg.welcome_seen = v;
        }
        cfg.beta_intro_revision = beta_intro_revision.unwrap_or(u32::from(legacy_beta_intro_seen));
        cfg.new_marks_revision = new_marks.0.unwrap_or(0);
        cfg.new_marks_seen = new_marks.1.unwrap_or(0);
        cfg.news_revision = news_revision.unwrap_or(0);
        if let Some(v) = parsed_notice_accepted {
            cfg.notice_accepted = v;
        }
        if let Some(v) = parsed_start_at_login {
            cfg.start_at_login = v;
        }
        if let Some(v) = parsed_favorite_added {
            cfg.favorite_added = v;
        }
        // Version 4 resets every previous channel preference to Stable (Beta).
        // Later explicit choices are saved with the new settings version.
        let channel_migrated =
            settings_version < 4 && parsed_update_channel == Some(crate::updates::Channel::Dev);
        if let Some(v) = parsed_update_channel.filter(|_| settings_version >= 4) {
            cfg.update_channel = v;
        }
        if let Some(v) = parsed_focus_vault {
            cfg.focus_vault = Some(v);
        }
        if let Some(v) = parsed_focus_sprint_min {
            cfg.focus_sprint_min = v;
        }
        if let Some(v) = parsed_focus_pomo_work_min {
            cfg.focus_pomo_work_min = v;
        }
        if let Some(v) = parsed_focus_pomo_break_min {
            cfg.focus_pomo_break_min = v;
        }
        if let Some(v) = parsed_share_save_dir {
            cfg.share_save_dir = Some(v);
        }
        if let Some(v) = parsed_share_hide_user {
            cfg.share_hide_user = v;
        }
        if let Some(v) = parsed_share_auto_accept {
            cfg.share_auto_accept = v;
        }
        if let Some(v) = parsed_share_encrypt_vault {
            cfg.share_encrypt_vault = v;
        }
        cfg.desktop_clock = clock;
        if let Some(v) = parsed_week_start {
            cfg.week_start = v;
        }
        if let Some(v) = parsed_logtime_setup_seen {
            cfg.logtime_setup_seen = v;
        }
        if let Some(v) = parsed_face_again_dismissed {
            cfg.face_again_dismissed = v;
        }
        if let Some(w) = parsed_window_width {
            cfg.ui.window_width = w;
        }
        if let Some(h) = parsed_window_height {
            cfg.ui.window_height = h;
        }
        if let Some(l) = parsed_home_layout {
            cfg.ui.home = Some(l);
            cfg.ui.home_large = parsed_home_large;
        }
        if let Some(pins) = parsed_sidebar_pins {
            cfg.ui.sidebar_pins = Some(pins);
        }
        if let Some(sections) = parsed_sidebar_collapsed {
            cfg.ui.sidebar_collapsed = sections;
        }
        if let Some(v) = parsed_sidebar_icons {
            cfg.ui.sidebar_icons = v;
        }
        if let Some(seen) = parsed_sidebar_seen {
            cfg.ui.sidebar_seen = seen;
        }
        let (cw, ch) = cfg.ui.clamped_window_size();
        cfg.ui.window_width = cw as u32;
        cfg.ui.window_height = ch as u32;
        if let Some(v) = parsed_eye_dim_enabled {
            cfg.eye_comfort.dim_enabled = v;
        }
        if let Some(v) = parsed_eye_dim_level.or(parsed_eye_dim_before) {
            cfg.eye_comfort.dim_level = v;
        }
        if let Some(v) = parsed_eye_tint {
            cfg.eye_comfort.tint = v;
        }
        if let Some(v) = parsed_eye_tint_strength {
            cfg.eye_comfort.tint_strength = v;
        }
        if let Some(v) = parsed_eye_reminder_enabled {
            cfg.eye_comfort.reminder_enabled = v;
        }
        if let Some(v) = parsed_eye_interval_mins {
            cfg.eye_comfort.interval_mins = v;
        }
        cfg.eye_comfort.normalize();
        if let Some(v) = parsed_vnc_log {
            cfg.vnc_log = v;
        }
        if let Some(dirs) = parsed_encrypt_dirs {
            cfg.encrypt_dirs = dirs;
        }
        cfg.sync_preset_from_toggles();
        Ok((cfg, warnings, channel_migrated))
    }
}
