use super::paths::{LEGACY_CONFIG, LEGACY_DATA, LEGACY_FACE};
use super::*;
use crate::test_dir::TestDir;
use std::ffi::OsString;
use std::os::unix::{ffi::OsStringExt, fs::symlink};

#[test]
fn unit_migrates_legacy_folders_unless_a_vault_is_mounted() {
    let tmp = TestDir::new("migrate");
    let home = tmp.path.clone();
    for legacy in [LEGACY_CONFIG, LEGACY_DATA, LEGACY_FACE] {
        fs::create_dir_all(home.join(legacy)).unwrap();
        fs::write(home.join(legacy).join("marker"), legacy).unwrap();
    }
    let mounted = "40 30 0:50 / /home/u/Private rw - fuse.gocryptfs sg-abc rw\n";
    let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(mounted));
    assert_eq!(paths.config_dir, home.join(LEGACY_CONFIG));
    assert_eq!(paths.vault_dir, home.join(LEGACY_DATA).join("vault"));
    assert_eq!(notes.len(), 3);
    let (unknown, _) = AppPaths::from_home(home.clone()).migrate_with(None);
    assert_eq!(unknown.data_dir, home.join(LEGACY_DATA));

    let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(""));
    assert_eq!(paths, AppPaths::from_home(home.clone()));
    assert_eq!(notes.len(), 3);
    assert_eq!(
        fs::read_to_string(paths.data_dir.join("marker")).unwrap(),
        LEGACY_DATA
    );
    assert_eq!(
        fs::read_to_string(paths.face_dir.join("marker")).unwrap(),
        LEGACY_FACE
    );
    assert!(!home.join(LEGACY_CONFIG).exists());

    // Both present: keep the new folder and leave the old one alone.
    fs::create_dir_all(home.join(LEGACY_CONFIG)).unwrap();
    let (paths, notes) = AppPaths::from_home(home.clone()).migrate_with(Some(""));
    assert_eq!(paths.config_dir, home.join(".config/sauron"));
    assert_eq!(notes.len(), 1);
}

#[test]
fn update_channel_migrates_to_stable_and_preserves_later_opt_ins() {
    use crate::updates::Channel;
    let tmp = TestDir::new("channel");
    let paths = AppPaths::from_home(tmp.path.clone());
    assert_eq!(
        Config::load(&paths).unwrap().update_channel,
        Channel::Stable
    );
    let (default_cfg, _, default_migrated) = Config::load_with_migration(&paths).unwrap();
    assert_eq!(default_cfg.update_channel, Channel::Stable);
    assert!(!default_migrated);
    fs::create_dir_all(&paths.config_dir).unwrap();
    for version in [
        "",
        "settings_version=1",
        "settings_version=2",
        "settings_version=3",
    ] {
        // Older Stable settings do not report a dev -> beta migration.
        let stable_old = format!("[Settings]\nupdate_channel=stable\n{version}\ntheme=light\n");
        fs::write(&paths.settings_file, stable_old).unwrap();
        let (stable_cfg, _, stable_migrated) = Config::load_with_migration(&paths).unwrap();
        assert_eq!(stable_cfg.update_channel, Channel::Stable);
        assert!(!stable_migrated);

        // Older Dev settings migrate to Stable (Beta) and report the migration.
        let old = format!("[Settings]\nupdate_channel=dev\n{version}\ntheme=light\n");
        fs::write(&paths.settings_file, old).unwrap();
        let (mut cfg, _, migrated) = Config::load_with_migration(&paths).unwrap();
        assert_eq!(cfg.update_channel, Channel::Stable);
        assert!(migrated);
        assert_eq!(cfg.theme, ThemeMode::Light);
        cfg.save_atomic(&paths).unwrap();
        let (reloaded, _, migrated_again) = Config::load_with_migration(&paths).unwrap();
        assert_eq!(reloaded.update_channel, Channel::Stable);
        assert!(!migrated_again);

        // Explicitly choosing Dev after upgrading is preserved under settings_version=4.
        cfg.update_channel = Channel::Dev;
        cfg.save_atomic(&paths).unwrap();
        let (opted_in, _, migrated_opt_in) = Config::load_with_migration(&paths).unwrap();
        assert_eq!(opted_in.update_channel, Channel::Dev);
        assert!(!migrated_opt_in);
    }
}

#[test]
fn unit_accent_saves_and_loads() {
    let tmp = TestDir::new("accent");
    let paths = AppPaths::from_home(tmp.path.clone());
    fs::create_dir_all(&paths.config_dir).unwrap();
    // Older files have no accent: the default.
    fs::write(&paths.settings_file, "[Settings]\ntheme=light\n").unwrap();
    assert_eq!(Config::load(&paths).unwrap().accent, Accent::Clay);
    // An unknown colour falls back to the default.
    fs::write(&paths.settings_file, "[Settings]\naccent=neon\n").unwrap();
    assert_eq!(Config::load(&paths).unwrap().accent, Accent::Clay);
    // Every colour survives a save and a load.
    for accent in Accent::ALL {
        let cfg = Config {
            accent,
            ..Config::default()
        };
        fs::write(&paths.settings_file, cfg.serialize_ini_bytes().unwrap()).unwrap();
        assert_eq!(Config::load(&paths).unwrap().accent, accent);
    }
}

#[test]
fn unit_parse_legacy_settings_ini_compat() {
    let tmp = TestDir::new("legacy");
    let paths = AppPaths::from_home(tmp.path.clone());
    fs::create_dir_all(&paths.config_dir).unwrap();
    let legacy = "\
[Settings]
theme=default
show_notifications=true
window_width=0
window_height=0
enable_net_watch=true
enable_clipboard_watch=true
preset=strict
zenity_alerts=true
encrypt_on_logout=true
encrypt_dirs=/home/example/Documents/very_secret_files_pls;
";
    fs::write(&paths.settings_file, legacy).unwrap();

    let cfg = Config::load(&paths).unwrap();
    assert_eq!(cfg.theme, ThemeMode::Dark);
    assert_eq!(cfg.preset, SecurityPreset::Strict);
    assert!(cfg.watch_vnc);
    assert!(cfg.watch_ssh);
    assert!(cfg.auto_alert_modal);
    assert_eq!(
        cfg.encrypt_dirs,
        vec![PathBuf::from(
            "/home/example/Documents/very_secret_files_pls"
        )]
    );
}

#[test]
fn unit_preset_plus_explicit_toggle_diverges_to_custom() {
    let raw = b"[Settings]\nsettings_version=2\npreset=strict\nwatch_tools=false\n";
    let cfg = Config::parse_ini_bytes(raw).unwrap();
    assert!(cfg.watch_vnc);
    assert!(cfg.watch_ssh);
    assert!(!cfg.watch_tools);
    assert!(cfg.auto_alert_modal);
    assert_eq!(cfg.preset, SecurityPreset::Custom);
}

#[test]
fn unit_asking_ports_is_on_for_every_preset_and_saved() {
    // On by default, and in a file from before the switch, whatever its
    // preset.
    assert!(Config::default().vnc_ask_ports);
    for preset in ["relaxed", "normal", "strict", "custom"] {
        let old = format!("[Settings]\nsettings_version=2\npreset={preset}\n");
        let cfg = Config::parse_ini_bytes(old.as_bytes()).unwrap();
        assert!(cfg.vnc_ask_ports && cfg.asks_ports(), "{preset}");
        // Switched off, it stays off and leaves the preset as it is.
        let off = format!("{old}vnc_ask_ports=false\n");
        let was = cfg.preset;
        let cfg = Config::parse_ini_bytes(off.as_bytes()).unwrap();
        assert!(!cfg.vnc_ask_ports, "{preset}");
        assert_eq!(cfg.preset, was);
    }
    // Saved and read back, it is what it was.
    let cfg = Config {
        vnc_ask_ports: false,
        ..Config::default()
    };
    let saved = cfg.serialize_ini_bytes().unwrap();
    assert!(String::from_utf8_lossy(&saved).contains("vnc_ask_ports=false\n"));
    assert!(!Config::parse_ini_bytes(&saved).unwrap().vnc_ask_ports);
}

#[test]
fn unit_older_files_get_ssh_and_rdp_from_their_preset() {
    // Saved by an earlier version, when Normal left SSH off (and RDP,
    // whose switch is gone: its old line is ignored).
    let old = b"[Settings]\npreset=normal\nwatch_vnc=true\nwatch_ssh=false\nwatch_rdp=false\n";
    let cfg = Config::parse_ini_bytes(old).unwrap();
    assert!(cfg.watch_ssh);
    assert_eq!(cfg.preset, SecurityPreset::Normal);
    // A Custom choice is kept as it was.
    let custom = b"[Settings]\npreset=custom\nwatch_ssh=false\n";
    assert!(!Config::parse_ini_bytes(custom).unwrap().watch_ssh);
    // Saved now, the switches are kept exactly.
    let mut cfg = Config {
        watch_ssh: false,
        ..Config::default()
    };
    cfg.sync_preset_from_toggles();
    let saved = cfg.serialize_ini_bytes().unwrap();
    assert!(!Config::parse_ini_bytes(&saved).unwrap().watch_ssh);
}

#[test]
fn unit_non_utf8_comment_and_path_roundtrip() {
    let tmp = TestDir::new("nonutf8");
    let paths = AppPaths::from_home(tmp.path.clone());
    let weird_dir = PathBuf::from(OsString::from_vec(
        b"/tmp/dir_\xFF_with;semi\\slash#hash=eq".to_vec(),
    ));
    let cfg = Config {
        encrypt_dirs: vec![weird_dir.clone()],
        ..Config::default()
    };
    cfg.save_atomic(&paths).unwrap();

    // Inject non-UTF-8 comment and non-UTF-8 unknown key.
    let mut bytes = fs::read(&paths.settings_file).unwrap();
    bytes.extend_from_slice(b"# non-utf8 comment \xFF\xFE\n");
    bytes.extend_from_slice(b"unknown_\xFF=123\n");
    fs::write(&paths.settings_file, bytes).unwrap();

    let loaded = Config::load(&paths).unwrap();
    assert_eq!(loaded.encrypt_dirs, vec![weird_dir]);
}

#[test]
fn unit_load_refuses_dangling_symlink() {
    let tmp = TestDir::new("dangling");
    let paths = AppPaths::from_home(tmp.path.clone());
    fs::create_dir_all(&paths.config_dir).unwrap();
    symlink(tmp.path.join("missing_target"), &paths.settings_file).unwrap();

    let err = Config::load(&paths).unwrap_err();
    assert!(matches!(err, ConfigError::SymlinkDetected(_)));
}

#[test]
fn unit_allow_github_ssh_defaults_false_and_roundtrips() {
    let def = Config::default();
    assert!(!def.allow_github_ssh);
    assert!(!def.auto_alert_modal);
    assert_eq!(def.preset, SecurityPreset::Relaxed);
    let cfg = Config {
        allow_github_ssh: true,
        ..def
    };
    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert!(loaded.allow_github_ssh);
    assert_eq!(loaded.preset, SecurityPreset::Relaxed);
}

#[test]
fn unit_share_settings_default_and_roundtrip() {
    let def = Config::default();
    assert_eq!(def.share_save_dir, None);
    assert!(!def.share_hide_user);
    assert!(!def.share_auto_accept);
    assert!(!def.share_encrypt_vault);

    let cfg = Config {
        share_save_dir: Some(PathBuf::from("/goinfre/student/Share")),
        share_hide_user: true,
        share_auto_accept: true,
        share_encrypt_vault: true,
        ..def
    };
    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert_eq!(
        loaded.share_save_dir,
        Some(PathBuf::from("/goinfre/student/Share"))
    );
    assert!(loaded.share_hide_user);
    assert!(loaded.share_auto_accept);
    assert!(loaded.share_encrypt_vault);
    // Dev builds always update by themselves: the old switch is let be.
    assert!(Config::parse_ini_bytes(b"[Settings]\nauto_update=false\n").is_ok());
    assert_eq!(loaded.preset, SecurityPreset::Relaxed);

    // Invalid relative path is rejected in strict mode and falls back in lenient mode.
    let bad = b"[Settings]\nshare_save_dir=relative/path\n";
    assert!(Config::parse_ini_bytes(bad).is_err());
    let (lenient_cfg, warnings, _) = Config::parse_ini_bytes_inner(bad, true).unwrap();
    assert_eq!(lenient_cfg.share_save_dir, None);
    assert!(!warnings.is_empty());
}

#[test]
fn the_news_and_enrolling_again_are_remembered() {
    let new = Config::default();
    assert!(!new.news_unseen(), "a new account sees the intro instead");
    assert!(!new.face_again_dismissed);
    let mut old = Config {
        welcome_seen: true,
        notice_accepted: true,
        beta_intro_revision: BETA_INTRO_REVISION,
        ..Config::default()
    };
    assert!(old.news_unseen());
    old.beta_intro_revision = BETA_INTRO_REVISION - 1;
    assert!(!old.news_unseen(), "the intro comes first");
    old.beta_intro_revision = BETA_INTRO_REVISION;
    (old.news_revision, old.face_again_dismissed) = (NEWS_REVISION, true);
    let back = Config::parse_ini_bytes(&old.serialize_ini_bytes().unwrap()).unwrap();
    assert!(!back.news_unseen());
    assert!(back.face_again_dismissed);
}

#[test]
fn unit_week_start_defaults_monday_and_roundtrips() {
    let def = Config::default();
    assert_eq!(def.week_start, 0);
    assert!(!def.logtime_setup_seen);

    let seen_cfg = Config {
        logtime_setup_seen: true,
        ..Config::default()
    };
    let seen_saved = seen_cfg.serialize_ini_bytes().unwrap();
    assert!(String::from_utf8_lossy(&seen_saved).contains("logtime_setup_seen=true\n"));
    assert!(
        Config::parse_ini_bytes(&seen_saved)
            .unwrap()
            .logtime_setup_seen
    );

    for (day, name) in [
        (0u8, "mon"),
        (1, "tue"),
        (2, "wed"),
        (3, "thu"),
        (4, "fri"),
        (5, "sat"),
        (6, "sun"),
    ] {
        let cfg = Config {
            week_start: day,
            ..Config::default()
        };
        let saved = cfg.serialize_ini_bytes().unwrap();
        assert!(String::from_utf8_lossy(&saved).contains(&format!("week_start={name}\n")));
        let loaded = Config::parse_ini_bytes(&saved).unwrap();
        assert_eq!(loaded.week_start, day);
    }

    let sunday_full = b"[Settings]\nweek_start=Sunday\n";
    assert_eq!(Config::parse_ini_bytes(sunday_full).unwrap().week_start, 6);

    let invalid = b"[Settings]\nweek_start=funday\n";
    assert!(Config::parse_ini_bytes(invalid).is_err());
    let (lenient, warnings, _) = Config::parse_ini_bytes_inner(invalid, true).unwrap();
    assert_eq!(lenient.week_start, 0);
    assert!(!warnings.is_empty());
}

#[test]
fn unit_ignore_rules_cidr_matching_and_roundtrip() {
    let mut cfg = Config::default();
    assert!(cfg.allow_crc_telemetry);
    assert!(cfg.allow_bocal);
    assert!(cfg.ignored_hosts.is_empty());

    cfg.allow_crc_telemetry = false;
    cfg.allow_bocal = false;
    cfg.ignored_hosts
        .insert("10.23.1.3".into(), "School SSH".into());
    cfg.ignored_hosts
        .insert("10.23.2.0/24".into(), "School servers".into());

    assert_eq!(
        cfg.matching_ignore_label(std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 23, 1, 3))),
        Some("School SSH".into())
    );
    assert_eq!(
        cfg.matching_ignore_label(std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 23, 2, 42))),
        Some("School servers".into())
    );
    assert_eq!(
        cfg.matching_ignore_label(std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 23, 3, 1))),
        None
    );

    // Bocal's switch names its own network first; the list covers the rest.
    let ip = |last| std::net::IpAddr::from([10, 23, 1, last]);
    assert_eq!(cfg.ignored_label(ip(3)).as_deref(), Some("School SSH"));
    assert_eq!(cfg.ignored_label(ip(4)), None);
    let with_bocal = Config {
        allow_bocal: true,
        ..cfg.clone()
    };
    for last in [3, 4] {
        let label = with_bocal.ignored_label(ip(last));
        assert_eq!(label.as_deref(), Some("Bocal (10.23.0.0/16)"));
    }
    let elsewhere = std::net::IpAddr::from([192, 0, 2, 7]);
    assert_eq!(with_bocal.ignored_label(elsewhere), None);

    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert!(!loaded.allow_crc_telemetry);
    assert!(!loaded.allow_bocal);
    assert_eq!(loaded.ignored_hosts, cfg.ignored_hosts);
    assert_eq!(loaded.preset, SecurityPreset::Relaxed);

    let bad = b"[Settings]\nignore_rule=not-an-ip School\n";
    assert!(Config::parse_ini_bytes(bad).is_err());
    let (lenient, warnings, _) = Config::parse_ini_bytes_inner(bad, true).unwrap();
    assert!(lenient.ignored_hosts.is_empty());
    assert!(!warnings.is_empty());
}

#[test]
fn unit_ui_prefs_window_size_clamps_and_roundtrips() {
    let mut cfg = Config::default();
    assert_eq!(cfg.ui.clamped_window_size(), (980., 640.));

    assert!(cfg.ui.set_window_size(1240.4, 810.6));
    assert!(!cfg.ui.set_window_size(1240., 811.)); // already at rounded size
    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert_eq!(loaded.ui.window_width, 1240);
    assert_eq!(loaded.ui.window_height, 811);

    // Undersized values clamp up to minimum; legacy 0 falls back to default.
    let small = b"[Settings]\nwindow_width=300\nwindow_height=200\n";
    let clamped = Config::parse_ini_bytes(small).unwrap();
    assert_eq!(clamped.ui.window_width, MIN_WINDOW_WIDTH);
    assert_eq!(clamped.ui.window_height, MIN_WINDOW_HEIGHT);
}

#[test]
fn new_marks_show_until_their_section_is_seen_and_again_at_a_new_revision() {
    // An account from an older version: every section's marks show.
    let old = b"[Settings]\nwelcome_seen=true\n";
    let mut cfg = Config::parse_ini_bytes(old).unwrap();
    assert!(cfg.new_marks_unseen(0) && cfg.new_marks_unseen(5));
    // Seeing one section takes only its marks away, and is saved.
    assert!(cfg.see_new_marks(5));
    assert!(!cfg.see_new_marks(5), "seen once is enough");
    assert!(!cfg.new_marks_unseen(5) && cfg.new_marks_unseen(0));
    let mut next = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert_eq!(next.new_marks_revision, NEW_MARKS_REVISION);
    assert!(!next.new_marks_unseen(5) && next.new_marks_unseen(0));
    // Marks of an older revision count as unseen everywhere.
    next.new_marks_revision = 0;
    assert!(next.new_marks_unseen(5));
    assert!(next.see_new_marks(0));
    assert!(next.new_marks_unseen(5), "a new revision starts over");
    // A new account sees none; a section that doesn't exist has none.
    let mut fresh = Config::default();
    fresh.see_all_new_marks();
    assert!(!fresh.new_marks_unseen(0) && !fresh.new_marks_unseen(7));
    assert!(!cfg.see_new_marks(99) && !cfg.new_marks_unseen(99));
}

#[test]
fn old_beta_completion_replays_until_current_revision_is_saved() {
    let legacy = b"[Settings]\nwelcome_seen=true\nbeta_intro_seen=true\nnotice_accepted=true\n";
    let mut cfg = Config::parse_ini_bytes(legacy).unwrap();
    assert!(cfg.notice_accepted);
    assert!(cfg.beta_intro_revision < BETA_INTRO_REVISION);
    cfg.beta_intro_revision = BETA_INTRO_REVISION;
    let next = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert_eq!(next.beta_intro_revision, BETA_INTRO_REVISION);
    assert!(next.notice_accepted);
}

#[test]
fn unit_eye_comfort_settings_default_clamp_and_roundtrip() {
    let mut cfg = Config::default();
    assert!(!cfg.eye_comfort.dim_enabled);
    assert_eq!(cfg.eye_comfort.interval_mins, 20);
    assert_eq!(cfg.eye_comfort.tint, crate::eye_comfort::EyeTint::Neutral);

    cfg.eye_comfort.dim_enabled = true;
    cfg.eye_comfort.dim_level = 45;
    cfg.eye_comfort.tint = crate::eye_comfort::EyeTint::CoolBlue;
    cfg.eye_comfort.tint_strength = 60;
    cfg.eye_comfort.reminder_enabled = true;
    cfg.eye_comfort.interval_mins = 30;

    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert_eq!(loaded.eye_comfort, cfg.eye_comfort);

    // Out-of-range values clamp cleanly.
    let raw = b"[Settings]\neye_dim=250\neye_tint_strength=200\neye_interval_mins=99\n";
    let clamped = Config::parse_ini_bytes(raw).unwrap();
    assert_eq!(clamped.eye_comfort.dim_level, 100);
    assert_eq!(clamped.eye_comfort.tint_strength, 100);
    assert_eq!(clamped.eye_comfort.interval_mins, 40);

    // A level from when the slider went on to darker looks the same, once.
    let old = Config::parse_ini_bytes(b"[Settings]\neye_dim_level=30\n").unwrap();
    assert_eq!(old.eye_comfort.dim_level, 50);
    let saved = old.serialize_ini_bytes().unwrap();
    let again = Config::parse_ini_bytes(&saved).unwrap();
    assert_eq!(again.eye_comfort.dim_level, 50);
    let both = b"[Settings]\neye_dim=20\neye_dim_level=90\n";
    let both = Config::parse_ini_bytes(both).unwrap();
    assert_eq!(both.eye_comfort.dim_level, 20);
}

#[test]
fn unit_focus_timer_lengths_default_clamp_and_roundtrip() {
    let mut cfg = Config::default();
    assert_eq!(cfg.focus_sprint_min, 25);
    assert_eq!(cfg.focus_pomo_work_min, 25);
    assert_eq!(cfg.focus_pomo_break_min, 5);

    cfg.focus_sprint_min = 50;
    cfg.focus_pomo_work_min = 40;
    cfg.focus_pomo_break_min = 10;
    let saved = cfg.serialize_ini_bytes().unwrap();
    let loaded = Config::parse_ini_bytes(&saved).unwrap();
    assert_eq!(loaded.focus_sprint_min, 50);
    assert_eq!(loaded.focus_pomo_work_min, 40);
    assert_eq!(loaded.focus_pomo_break_min, 10);

    // Out-of-range values clamp cleanly.
    let raw = b"[Settings]\nfocus_sprint_min=999\nfocus_pomo_work_min=0\nfocus_pomo_break_min=90\n";
    let clamped = Config::parse_ini_bytes(raw).unwrap();
    assert_eq!(clamped.focus_sprint_min, crate::focus::MAX_SPRINT_MIN);
    assert_eq!(clamped.focus_pomo_work_min, crate::focus::MIN_POMO_WORK_MIN);
    assert_eq!(
        clamped.focus_pomo_break_min,
        crate::focus::MAX_POMO_BREAK_MIN
    );
}

#[test]
fn unit_sidebar_pins_and_folded_sections_roundtrip() {
    use crate::{cli::Tab, sidebar::Section};
    let def = Config::default();
    assert_eq!(def.ui.pins(), crate::sidebar::DEFAULT_PINS.to_vec());
    // Untouched: nothing written, so a later default still applies.
    let saved = def.serialize_ini_bytes().unwrap();
    assert!(!String::from_utf8_lossy(&saved).contains("sidebar_"));

    let mut cfg = Config::default();
    cfg.ui.sidebar_pins = Some(vec![Tab::Vault, Tab::Monitor]);
    cfg.ui.sidebar_collapsed = vec![Section::Tools];
    let loaded = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert_eq!(loaded.ui.pins(), vec![Tab::Vault, Tab::Monitor]);
    assert_eq!(loaded.ui.sidebar_collapsed, vec![Section::Tools]);

    cfg.ui.sidebar_icons = true;
    cfg.ui.sidebar_seen = vec!["eyes-2".into()];
    let loaded = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert!(loaded.ui.sidebar_icons);
    assert_eq!(loaded.ui.sidebar_seen, vec!["eyes-2".to_string()]);

    // Everything unpinned stays unpinned.
    cfg.ui.sidebar_pins = Some(Vec::new());
    let loaded = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert!(loaded.ui.pins().is_empty());
}

#[test]
fn ipv4_mapped_rules_use_the_right_prefix() {
    use std::net::{IpAddr, Ipv4Addr};
    let inside = IpAddr::V4(Ipv4Addr::new(10, 23, 4, 5));
    let outside = IpAddr::V4(Ipv4Addr::new(10, 24, 4, 5));
    // /112 over the mapped range is a /16 over IPv4.
    assert!(Config::ip_matches_target(inside, "::ffff:10.23.0.0/112"));
    assert!(!Config::ip_matches_target(outside, "::ffff:10.23.0.0/112"));
    assert!(Config::ip_matches_target(inside, "::ffff:10.23.4.5/128"));
    assert!(Config::ip_matches_target(inside, "::ffff:0.0.0.0/96"));
    // Wider than the mapped range: still no panic, compared as IPv6.
    assert!(Config::ip_matches_target(inside, "::ffff:10.23.0.0/80"));
    assert!(Config::ip_matches_target(inside, "::ffff:0.0.0.0/0"));
    assert!(!Config::ip_matches_target(inside, "2001:db8::/32"));
}

#[test]
fn daily_clock_goal_is_not_reused_as_a_weekly_goal() {
    let cfg =
        Config::parse_ini_bytes(b"[Settings]\nclock_goal_mins=300\nclock_seconds=false\n").unwrap();
    assert_eq!(cfg.desktop_clock.weekly_goal_secs(), 108000);
    assert!(!cfg.desktop_clock.seconds);
}

#[test]
fn files_with_the_old_motion_switches_load_and_drop_them() {
    // Whatever they held: GNOME's animation setting decides.
    for old in [
        "reduce_motion=true
clock_motion=false
",
        "reduce_motion=false
",
        "reduce_motion=maybe
clock_motion=maybe
",
    ] {
        let file = format!(
            "[Settings]
{old}clock_seconds=false
"
        );
        let cfg = Config::parse_ini_bytes(file.as_bytes()).unwrap();
        assert!(cfg.desktop_clock.motion);
        assert!(!cfg.desktop_clock.seconds, "the rest is read");
        let saved = String::from_utf8(cfg.serialize_ini_bytes().unwrap()).unwrap();
        assert!(!saved.contains("motion"), "{saved}");
    }
}

#[test]
fn desktop_clock_round_trip_and_validation() {
    let mut cfg = Config::parse_ini_bytes(b"[Settings]\nweek_start=mon\n").unwrap();
    assert_eq!(cfg.desktop_clock, ClockPrefs::default());
    assert!(cfg.desktop_clock.enabled && !cfg.desktop_clock.reminder);
    assert!(cfg.desktop_clock.docked);
    assert!(!cfg.desktop_clock.attendo_linked);
    assert!(cfg.desktop_clock.pause_in_calls && cfg.desktop_clock.one_at_a_time);
    cfg.desktop_clock = ClockPrefs {
        enabled: false,
        docked: false,
        position: (980, 123),
        seconds: false,
        // Not saved: GNOME's animation setting decides it at run time.
        motion: true,
        attendo_linked: true,
        weekly_goal_mins: 1830,
        reminder: true,
        idle_mins: 7,
        warn_secs: 30,
        follow_attendo: false,
        show_need: false,
        need_weekdays: true,
        shows: crate::config::TimerShows::Week,
        total_first: true,
        click_away: false,
        notifications: false,
        dnd: true,
        tools: crate::config::IslandTools {
            focus: false,
            breaks: true,
            privacy: false,
            alerts: true,
            share: false,
        },
        pause_in_calls: false,
        one_at_a_time: false,
    };
    assert_eq!(
        Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap())
            .unwrap()
            .desktop_clock,
        cfg.desktop_clock
    );
    // A clock pinned by an earlier version is free to move: nothing could
    // unpin it any more.
    let old = Config::parse_ini_bytes(b"[Settings]\nclock_pinned=true\nclock_x=10\n").unwrap();
    assert_eq!(old.desktop_clock.position.0, 10);
    assert!(!String::from_utf8(old.serialize_ini_bytes().unwrap())
        .unwrap()
        .contains("pinned"));
    // The swap saved by earlier versions, the other way round: today's hours
    // are there for everybody, until it's asked for now.
    for old in ["true", "false"] {
        let ini = format!("[Settings]\nclock_timer_first={old}\n");
        let old = Config::parse_ini_bytes(ini.as_bytes()).unwrap();
        assert!(!old.desktop_clock.total_first);
        assert!(!String::from_utf8(old.serialize_ini_bytes().unwrap())
            .unwrap()
            .contains("timer_first"));
    }
    for invalid in [
        "clock_enabled=maybe",
        "clock_x=1001",
        "clock_y=-1",
        "clock_attendo_linked=unknown",
        "clock_weekly_goal_mins=0",
        "clock_weekly_goal_mins=10081",
        "clock_idle_mins=61",
        "clock_warn_secs=20",
        "clock_shows=3",
        "clock_click_away=sometimes",
        "clock_total_first=both",
        "clock_notifications=perhaps",
        "clock_dnd=2",
        "clock_pause_in_calls=2",
        "clock_one_at_a_time=perhaps",
        "clock_show_alerts=often",
    ] {
        let ini = format!("[Settings]\n{invalid}\n");
        assert!(Config::parse_ini_bytes(ini.as_bytes()).is_err());
        let (partial, warnings, _) = Config::parse_ini_bytes_inner(ini.as_bytes(), true).unwrap();
        assert!(!warnings.is_empty());
        assert_eq!(partial.desktop_clock, ClockPrefs::default());
    }
}

#[test]
fn a_read_that_fails_for_a_moment_is_tried_again_at_start() {
    let home = std::env::temp_dir().join(format!("sg-retry-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    // No file yet: a normal first start.
    let (first, ..) = Config::load_at_start(&paths).unwrap();
    assert_eq!(first, Config::default());
    let mine = Config {
        welcome_seen: true,
        ..Config::default()
    };
    mine.save_atomic(&paths).unwrap();
    let file = paths.settings_file.clone();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let back = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    });
    let (c, warnings, _) = Config::load_at_start(&paths).unwrap();
    back.join().unwrap();
    assert!(warnings.is_empty());
    assert_eq!(c, mine);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_share_folder_that_cant_be_written_down_is_left_out() {
    let cfg = Config {
        theme: ThemeMode::Dark,
        share_save_dir: Some("/home/me/My files ".into()),
        ..Config::default()
    };
    let saved = Config::parse_ini_bytes(&cfg.serialize_ini_bytes().unwrap()).unwrap();
    assert_eq!(saved.theme, ThemeMode::Dark);
    assert_eq!(saved.share_save_dir, None);
}

#[test]
fn the_network_watcher_starts_again_when_a_setting_it_reads_changes() {
    let key = |change: fn(&mut Config)| {
        let mut cfg = Config::default();
        change(&mut cfg);
        cfg.net_watch_key()
    };
    let before = key(|_| {});
    let read: [fn(&mut Config); 10] = [
        |c| c.watch_vnc = !c.watch_vnc,
        |c| c.vnc_ask_ports = !c.vnc_ask_ports,
        |c| c.watch_ssh = !c.watch_ssh,
        |c| c.allow_github_ssh = !c.allow_github_ssh,
        |c| c.allow_crc_telemetry = !c.allow_crc_telemetry,
        |c| c.allow_bocal = !c.allow_bocal,
        |c| drop(c.ignored_hosts.insert("192.0.2.7".into(), "Printer".into())),
        |c| c.watch_tools = !c.watch_tools,
        |c| drop(c.custom_ports.insert(4242, "Lab".into())),
        |c| c.vnc_log = "/tmp/other.log".into(),
    ];
    for (i, change) in read.into_iter().enumerate() {
        assert_ne!(key(change), before, "setting {i} doesn't restart it");
    }
    // Anything else leaves it running, with what it has seen.
    let other = key(|c| {
        c.watch_sessions = !c.watch_sessions;
        c.auto_alert_modal = !c.auto_alert_modal;
        c.start_at_login = !c.start_at_login;
    });
    assert_eq!(other, before);
}

#[test]
fn asking_is_on_for_every_preset_until_switched_off() {
    let mut cfg = Config::default();
    assert!(cfg.asks_ports(), "on from the start, Relaxed included");
    let presets = [
        SecurityPreset::Normal,
        SecurityPreset::Relaxed,
        SecurityPreset::Strict,
    ];
    for preset in presets {
        cfg.apply_preset(preset);
        assert!(cfg.asks_ports(), "{preset:?}");
    }
    // Its own switch: flipping it leaves the preset as it is, and choosing
    // a preset leaves it as it is.
    cfg.vnc_ask_ports = false;
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Strict);
    for preset in presets {
        cfg.apply_preset(preset);
        assert!(!cfg.asks_ports(), "{preset:?}");
    }
    cfg.vnc_ask_ports = true;
    cfg.watch_vnc = false;
    assert!(
        !cfg.asks_ports(),
        "nothing to ask about with VNC not watched"
    );
}
