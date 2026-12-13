use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sauron::audit::{AuditError, AuditLogger, DEFAULT_MAX_BYTES};
use sauron::cli::{parse_cli_args, CliAction, Tab};
use sauron::config::{AppPaths, Config, ConfigError, SecurityPreset, ThemeMode};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "screenguard_m1_{}_{}_{}_{}",
            name,
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create isolated test temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn mode_bits(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .expect("symlink_metadata")
        .permissions()
        .mode()
        & 0o777
}

// ============================================================================
// Config (F2) Integration Tests
// ============================================================================

#[test]
fn config_paths_from_home() {
    let tmp = TestDir::new("cfg_paths");
    let home = tmp.path().to_path_buf();
    let paths = AppPaths::from_home(home.clone());

    assert_eq!(paths.home_dir, home);
    assert_eq!(paths.config_dir, home.join(".config/sauron"));
    assert_eq!(paths.data_dir, home.join(".local/share/sauron"));
    assert_eq!(paths.vault_dir, home.join(".local/share/sauron/vault"));
    assert_eq!(
        paths.settings_file,
        home.join(".config/sauron/settings.ini")
    );
    assert_eq!(paths.audit_log, home.join(".local/share/sauron/audit.log"));
    assert_eq!(
        paths.manifest_file,
        home.join(".local/share/sauron/vault/manifest.ini")
    );
}

#[test]
fn config_load_missing_returns_relaxed_defaults() {
    let tmp = TestDir::new("cfg_missing");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());

    let cfg = Config::load(&paths).expect("load missing config");
    // Relaxed is the default preset since the audit system (72fbc7f).
    assert_eq!(cfg.preset, SecurityPreset::Relaxed);
    assert_eq!(cfg.theme, ThemeMode::System);
    assert!(cfg.watch_vnc);
    // SSH is watched from the start, like every connection.
    assert!(cfg.watch_ssh);
    // Relaxed: everything is watched, but alerts don't open pop-up windows.
    assert!(!cfg.auto_alert_modal);
    assert!(cfg.encrypt_dirs.is_empty());
    assert!(!paths.config_dir.exists());
    assert!(!paths.settings_file.exists());
}

#[test]
fn config_save_atomic_and_load_roundtrip() {
    let tmp = TestDir::new("cfg_roundtrip");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());

    // Pre-create with overly permissive permissions to verify tightening to 0700/0600.
    fs::create_dir_all(&paths.config_dir).unwrap();
    fs::set_permissions(&paths.config_dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&paths.settings_file, b"stale=1\n").unwrap();
    fs::set_permissions(&paths.settings_file, fs::Permissions::from_mode(0o644)).unwrap();

    let dir_a = tmp.path().join("My Docs:Private");
    let dir_b = tmp.path().join("semi;colon\\slash#hash=eq");
    let dir_c = tmp.path().join("unicode_données_🔒");

    let mut cfg = Config::default();
    cfg.apply_preset(SecurityPreset::Strict);
    cfg.watch_tools = false;
    cfg.sync_preset_from_toggles();
    cfg.theme = ThemeMode::Light;
    cfg.encrypt_dirs = vec![dir_a.clone(), dir_b.clone(), dir_c.clone()];

    cfg.save_atomic(&paths).expect("save_atomic");

    assert_eq!(mode_bits(&paths.config_dir), 0o700);
    assert_eq!(mode_bits(&paths.settings_file), 0o600);

    // Ensure no leftover .tmp files exist in config_dir.
    let entries: Vec<_> = fs::read_dir(&paths.config_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["settings.ini".to_string()]);

    let loaded = Config::load(&paths).expect("load saved config");
    assert_eq!(loaded, cfg);
    assert_eq!(loaded.preset, SecurityPreset::Custom);
    assert_eq!(loaded.theme, ThemeMode::Light);
}

#[test]
fn config_tolerates_unknown_keys_comments_and_blank_lines() {
    let tmp = TestDir::new("cfg_legacy");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.config_dir).unwrap();

    let ini = "\
# Leading comment
; Semicolon comment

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
encrypt_dirs=/tmp/secret_one;/tmp/secret_two;
";
    fs::write(&paths.settings_file, ini).unwrap();

    let cfg = Config::load(&paths).unwrap();
    assert_eq!(cfg.theme, ThemeMode::Dark);
    assert_eq!(cfg.preset, SecurityPreset::Strict);
    assert!(cfg.watch_vnc);
    assert!(cfg.watch_ssh);
    assert!(cfg.auto_alert_modal);
    assert_eq!(
        cfg.encrypt_dirs,
        vec![
            PathBuf::from("/tmp/secret_one"),
            PathBuf::from("/tmp/secret_two")
        ]
    );
}

#[test]
fn config_refuses_symlinks_on_dir_and_file() {
    // 1. Symlinked settings.ini (live and dangling)
    let tmp = TestDir::new("cfg_sym_file");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.config_dir).unwrap();

    let victim = tmp.path().join("victim.ini");
    fs::write(&victim, b"keep=me\n").unwrap();
    symlink(&victim, &paths.settings_file).unwrap();

    assert!(matches!(
        Config::load(&paths),
        Err(ConfigError::SymlinkDetected(_))
    ));
    assert!(matches!(
        Config::default().save_atomic(&paths),
        Err(ConfigError::SymlinkDetected(_))
    ));
    assert_eq!(fs::read(&victim).unwrap(), b"keep=me\n");

    // 2. Symlinked config_dir
    let tmp2 = TestDir::new("cfg_sym_dir");
    let paths2 = AppPaths::from_home(tmp2.path().to_path_buf());
    fs::create_dir_all(paths2.config_dir.parent().unwrap()).unwrap();
    let real_dir = tmp2.path().join("real_cfg");
    fs::create_dir_all(&real_dir).unwrap();
    symlink(&real_dir, &paths2.config_dir).unwrap();

    assert!(matches!(
        Config::load(&paths2),
        Err(ConfigError::SymlinkDetected(_))
    ));
    assert!(matches!(
        Config::default().save_atomic(&paths2),
        Err(ConfigError::SymlinkDetected(_))
    ));
    assert!(!real_dir.join("settings.ini").exists());
}

#[test]
fn config_presets_and_sync_from_toggles() {
    let mut cfg = Config::default();
    assert_eq!(cfg.preset, SecurityPreset::Relaxed);

    cfg.apply_preset(SecurityPreset::Relaxed);
    assert!(cfg.watch_vnc && cfg.watch_ssh && cfg.watch_tools);
    assert!(!cfg.auto_alert_modal);
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Relaxed);

    cfg.apply_preset(SecurityPreset::Strict);
    assert!(cfg.watch_vnc && cfg.watch_ssh && cfg.watch_tools);
    assert!(cfg.auto_alert_modal);
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Strict);

    // Diverge one toggle -> Custom
    cfg.watch_ssh = false;
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Custom);

    // Theme & encrypt_dirs do not affect preset sync
    cfg.apply_preset(SecurityPreset::Normal);
    cfg.theme = ThemeMode::Light;
    cfg.encrypt_dirs.push(PathBuf::from("/tmp/example"));
    cfg.sync_preset_from_toggles();
    assert_eq!(cfg.preset, SecurityPreset::Normal);
}

#[test]
fn config_rejects_control_chars_in_encrypt_dirs() {
    let tmp = TestDir::new("cfg_ctrl");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());

    for bad in [
        PathBuf::from("/tmp/evil\nwatch_vnc=false"),
        PathBuf::from("/tmp/evil\rkey=val"),
        PathBuf::from("/tmp/evil\0null"),
    ] {
        let cfg = Config {
            encrypt_dirs: vec![bad],
            ..Config::default()
        };
        assert!(matches!(
            cfg.save_atomic(&paths),
            Err(ConfigError::InvalidPath(_))
        ));
    }
    assert!(!paths.settings_file.exists());
}

// ============================================================================
// Audit (F3) Integration Tests
// ============================================================================

#[test]
fn audit_creates_dirs_0700_and_file_0600() {
    let tmp = TestDir::new("audit_create");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    let logger = AuditLogger::new(paths.audit_log.clone());
    assert_eq!(logger.max_bytes(), DEFAULT_MAX_BYTES);

    logger
        .log_event("APP_START", "ScreenGuard initialized")
        .expect("log_event");

    assert_eq!(mode_bits(&paths.data_dir), 0o700);
    assert_eq!(mode_bits(&paths.audit_log), 0o600);

    let content = fs::read_to_string(&paths.audit_log).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 1);
    let line = lines[0];
    assert!(line.starts_with('['));
    assert!(line.contains("Z] APP_START: ScreenGuard initialized"));
    // Check RFC 3339 UTC shape: [YYYY-MM-DDTHH:MM:SSZ]
    assert_eq!(&line[5..6], "-");
    assert_eq!(&line[8..9], "-");
    assert_eq!(&line[11..12], "T");
    assert_eq!(&line[14..15], ":");
    assert_eq!(&line[17..18], ":");
    assert_eq!(&line[20..22], "Z]");
}

#[test]
fn audit_tightens_loose_existing_permissions() {
    let tmp = TestDir::new("audit_perms");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::set_permissions(&paths.data_dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&paths.audit_log, "[2026-01-01T00:00:00Z] SEED: existing\n").unwrap();
    fs::set_permissions(&paths.audit_log, fs::Permissions::from_mode(0o644)).unwrap();

    let logger = AuditLogger::new(paths.audit_log.clone());
    logger.log_event("NEXT", "appended").unwrap();

    assert_eq!(mode_bits(&paths.data_dir), 0o700);
    assert_eq!(mode_bits(&paths.audit_log), 0o600);
    let content = fs::read_to_string(&paths.audit_log).unwrap();
    assert!(content.starts_with("[2026-01-01T00:00:00Z] SEED: existing\n"));
    assert_eq!(content.lines().count(), 2);
}

#[test]
fn audit_refuses_live_and_dangling_symlinks() {
    let tmp = TestDir::new("audit_sym_file");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.data_dir).unwrap();

    let victim = tmp.path().join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    symlink(&victim, &paths.audit_log).unwrap();

    let logger = AuditLogger::new(paths.audit_log.clone());
    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::SymlinkDetected(_))
    ));
    assert_eq!(fs::read(&victim).unwrap(), b"keep");

    // Dangling symlink
    fs::remove_file(&paths.audit_log).unwrap();
    let dangling_target = tmp.path().join("nonexistent.txt");
    symlink(&dangling_target, &paths.audit_log).unwrap();

    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::SymlinkDetected(_))
    ));
    assert!(!dangling_target.exists());
}

#[test]
fn audit_refuses_symlink_parent_and_ancestor() {
    // (a) Parent itself is a symlink
    let tmp = TestDir::new("audit_sym_parent");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(paths.data_dir.parent().unwrap()).unwrap();
    let target_dir = tmp.path().join("target_dir");
    fs::create_dir_all(&target_dir).unwrap();
    symlink(&target_dir, &paths.data_dir).unwrap();

    let logger = AuditLogger::new(paths.audit_log.clone());
    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::SymlinkDetected(_))
    ));
    assert!(!target_dir.join("audit.log").exists());

    // (b) Missing subdir under a symlinked ancestor (~/.local/share -> target)
    let tmp2 = TestDir::new("audit_sym_anc");
    let paths2 = AppPaths::from_home(tmp2.path().to_path_buf());
    let local_dir = tmp2.path().join(".local");
    fs::create_dir_all(&local_dir).unwrap();
    let share_target = tmp2.path().join("share_target");
    fs::create_dir_all(&share_target).unwrap();
    symlink(&share_target, local_dir.join("share")).unwrap();

    let logger2 = AuditLogger::new(paths2.audit_log.clone());
    assert!(matches!(
        logger2.log_event("EV", "det"),
        Err(AuditError::SymlinkDetected(_))
    ));
    assert!(!share_target.join("sauron").exists());
}

#[test]
fn audit_refuses_directory_and_fifos() {
    // (a) audit.log is a directory
    let tmp = TestDir::new("audit_dir_fifo");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.audit_log).unwrap();

    let logger = AuditLogger::new(paths.audit_log.clone());
    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::NotRegularFile(_))
    ));

    // (b) mkfifo with NO reader -> returns immediately (no hang!) with NotRegularFile
    fs::remove_dir(&paths.audit_log).unwrap();
    let status = Command::new("/usr/bin/mkfifo")
        .arg(&paths.audit_log)
        .status()
        .expect("run mkfifo");
    assert!(status.success());

    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::NotRegularFile(_))
    ));
}

#[test]
fn audit_refuses_fifo_with_nonblocking_reader() {
    use std::os::unix::fs::OpenOptionsExt;

    let tmp = TestDir::new("audit_fifo_reader");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.data_dir).unwrap();

    let status = Command::new("/usr/bin/mkfifo")
        .arg(&paths.audit_log)
        .status()
        .expect("run mkfifo");
    assert!(status.success());

    let _reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&paths.audit_log)
        .expect("open nonblocking fifo reader");

    let logger = AuditLogger::new(paths.audit_log.clone());
    assert!(matches!(
        logger.log_event("EV", "det"),
        Err(AuditError::NotRegularFile(_))
    ));
}

#[test]
fn audit_sanitizes_crlf_and_nul() {
    let tmp = TestDir::new("audit_sanitize");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    let logger = AuditLogger::new(paths.audit_log.clone());

    logger
        .log_event("EV\r\nFAKE", "msg\n[2026-01-01T00:00:00Z] FORGE: x\0y")
        .unwrap();

    let raw = fs::read(&paths.audit_log).unwrap();
    assert!(!raw.contains(&b'\r'));
    assert!(!raw.contains(&b'\0'));
    let newline_count = raw.iter().filter(|&&b| b == b'\n').count();
    assert_eq!(newline_count, 1);
    assert!(raw.ends_with(b"\n"));
}

#[test]
fn audit_rotates_at_max_bytes_and_refuses_symlink_backup() {
    // (a) Multi-write rotation + second rotation overwrites .1
    let tmp = TestDir::new("audit_rotate");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    let backup = paths.data_dir.join("audit.log.1");
    let logger = AuditLogger::with_max_bytes(paths.audit_log.clone(), 140);

    for i in 0..5 {
        logger
            .log_event("ROTATE_TEST", &format!("entry_{i:02}"))
            .unwrap();
    }

    assert!(backup.exists());
    assert!(paths.audit_log.exists());
    assert_eq!(mode_bits(&backup), 0o600);
    assert_eq!(mode_bits(&paths.audit_log), 0o600);
    assert!(fs::metadata(&backup).unwrap().len() <= 140);
    assert!(fs::metadata(&paths.audit_log).unwrap().len() <= 140);

    let rotated_text = fs::read_to_string(&backup).unwrap();
    let current_text = fs::read_to_string(&paths.audit_log).unwrap();
    assert!(current_text.contains("entry_04"));
    assert!(!rotated_text.is_empty());

    // Trigger another rotation to verify .1 is overwritten cleanly
    for i in 5..10 {
        logger
            .log_event("ROTATE_TEST", &format!("entry_{i:02}"))
            .unwrap();
    }
    let rotated_text_2 = fs::read_to_string(&backup).unwrap();
    let current_text_2 = fs::read_to_string(&paths.audit_log).unwrap();
    assert!(current_text_2.contains("entry_09"));
    assert!(!rotated_text_2.contains("entry_00"));

    // (b) Single line > max_bytes: write 1 does NOT create empty .1; write 2 moves write 1 to .1
    let tmp2 = TestDir::new("audit_rotate_oversize");
    let paths2 = AppPaths::from_home(tmp2.path().to_path_buf());
    let backup2 = paths2.data_dir.join("audit.log.1");
    let logger2 = AuditLogger::with_max_bytes(paths2.audit_log.clone(), 16);

    logger2.log_event("BIG", "first_entry").unwrap();
    assert!(!backup2.exists());
    assert!(paths2.audit_log.exists());

    logger2.log_event("BIG", "second_entry").unwrap();
    assert!(backup2.exists());
    assert!(fs::read_to_string(&backup2)
        .unwrap()
        .contains("first_entry"));
    assert!(fs::read_to_string(&paths2.audit_log)
        .unwrap()
        .contains("second_entry"));

    // (c) Pre-place symlink at audit.log.1 -> rotation refuses without touching symlink target
    let tmp3 = TestDir::new("audit_rotate_sym");
    let paths3 = AppPaths::from_home(tmp3.path().to_path_buf());
    let backup3 = paths3.data_dir.join("audit.log.1");
    let logger3 = AuditLogger::with_max_bytes(paths3.audit_log.clone(), 16);

    logger3.log_event("FIRST", "line_one").unwrap();
    let victim = tmp3.path().join("victim_backup.txt");
    fs::write(&victim, b"untouched").unwrap();
    symlink(&victim, &backup3).unwrap();

    assert!(matches!(
        logger3.log_event("SECOND", "line_two"),
        Err(AuditError::SymlinkDetected(_))
    ));
    assert_eq!(fs::read(&victim).unwrap(), b"untouched");
}

#[test]
fn audit_multithreaded_concurrent_writes_with_rotation() {
    let tmp = TestDir::new("audit_mt");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    let shared_logger = AuditLogger::with_max_bytes(paths.audit_log.clone(), 512);

    let threads = 8;
    let per_thread = 40;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::with_capacity(threads);

    for tid in 0..threads {
        let log_path = paths.audit_log.clone();
        let cloned = shared_logger.clone();
        let bar = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            // Mix cloned logger and fresh AuditLogger instances to test both Mutex and flock.
            let logger = if tid % 2 == 0 {
                cloned
            } else {
                AuditLogger::with_max_bytes(log_path, 512)
            };
            bar.wait();
            for seq in 0..per_thread {
                logger
                    .log_event("MT_EV", &format!("t={tid} seq={seq}"))
                    .expect("concurrent log_event");
            }
        }));
    }

    for h in handles {
        h.join().expect("join thread");
    }

    for p in [&paths.audit_log, &paths.data_dir.join("audit.log.1")] {
        if p.exists() {
            let content = fs::read_to_string(p).unwrap();
            for line in content.lines() {
                assert!(line.starts_with('['));
                assert!(line.contains("Z] MT_EV: t="));
            }
        }
    }
    let current = fs::read_to_string(&paths.audit_log).unwrap();
    assert!(!current.is_empty());
}

#[test]
fn audit_cross_process_flock_blocks_until_release() {
    let tmp = TestDir::new("audit_flock");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::write(&paths.audit_log, b"").unwrap();
    fs::set_permissions(&paths.audit_log, fs::Permissions::from_mode(0o600)).unwrap();

    let mut child = Command::new("/usr/bin/flock")
        .arg(&paths.audit_log)
        .arg("/bin/sh")
        .arg("-c")
        .arg("echo LOCKED; read dummy")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn /usr/bin/flock");

    let mut stdout = BufReader::new(child.stdout.take().expect("child stdout"));
    let mut ready_line = String::new();
    stdout.read_line(&mut ready_line).expect("read LOCKED");
    assert_eq!(ready_line.trim(), "LOCKED");

    let logger = AuditLogger::new(paths.audit_log.clone());
    let handle = thread::spawn(move || logger.log_event("AFTER_FLOCK", "released"));

    thread::sleep(Duration::from_millis(75));
    assert!(
        !handle.is_finished(),
        "AuditLogger should block while external flock holds LOCK_EX"
    );

    // Close child's stdin to let `read dummy` exit and release flock.
    let mut stdin = child.stdin.take().expect("child stdin");
    let _ = stdin.write_all(b"\n");
    drop(stdin);

    let status = child.wait().expect("wait flock child");
    assert!(status.success());

    handle
        .join()
        .expect("join logger thread")
        .expect("log_event");
    let content = fs::read_to_string(&paths.audit_log).unwrap();
    assert!(content.contains("AFTER_FLOCK: released"));
}

// ============================================================================
// CLI (F12-parser & Binary) Integration Tests
// ============================================================================

#[test]
fn cli_parser_and_binary_execution() {
    assert_eq!(
        parse_cli_args(Vec::<String>::new()),
        Ok(CliAction::RunGui {
            initial_tab: Tab::Home
        })
    );
    assert_eq!(
        parse_cli_args(["--settings".to_string()]),
        Ok(CliAction::RunGui {
            initial_tab: Tab::Settings
        })
    );
    assert!(parse_cli_args(["--logout".to_string()]).is_err());

    let tmp = TestDir::new("cli_bin");
    let bin = env!("CARGO_BIN_EXE_sauron");

    // --version without DISPLAY, isolated HOME, must create no files
    let out_v = Command::new(bin)
        .arg("--version")
        .env("HOME", tmp.path())
        .env_remove("DISPLAY")
        .output()
        .expect("run sauron --version");
    assert!(out_v.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_v.stdout).trim(),
        format!("sauron {}", env!("CARGO_PKG_VERSION"))
    );
    assert!(!tmp.path().join(".config").exists());
    assert!(!tmp.path().join(".local").exists());

    // -V
    let out_short = Command::new(bin)
        .arg("-V")
        .env("HOME", tmp.path())
        .env_remove("DISPLAY")
        .output()
        .expect("run sauron -V");
    assert!(out_short.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_short.stdout).trim(),
        format!("sauron {}", env!("CARGO_PKG_VERSION"))
    );

    let help = Command::new(bin)
        .arg("--help")
        .env("HOME", tmp.path())
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Home (default)"));

    // Unknown flag exits 2 with stderr message
    let out_bad = Command::new(bin)
        .arg("--bad-flag")
        .env("HOME", tmp.path())
        .env_remove("DISPLAY")
        .output()
        .expect("run sauron --bad-flag");
    assert_eq!(out_bad.status.code(), Some(2));
    let mut stderr_str = String::new();
    stderr_str.push_str(&String::from_utf8_lossy(&out_bad.stderr));
    assert!(stderr_str.contains("Unknown argument: '--bad-flag'"));
}

#[test]
fn config_load_with_fallback_recovers_corrupted_values_and_preserves_valid() {
    let tmp = TestDir::new("cfg_fallback");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.config_dir).unwrap();

    // All three invalid keys (mirrors T2-F2-02) -> strict Config::load errors, fallback recovers defaults
    let all_bad = "[Settings]\ntheme=NeonPink\nwatch_vnc=maybe\npreset=Bogus\n";
    fs::write(&paths.settings_file, all_bad).unwrap();

    assert!(matches!(
        Config::load(&paths),
        Err(ConfigError::Parse { .. })
    ));

    let (cfg, warnings) = Config::load_with_fallback(&paths).expect("fallback load");
    assert_eq!(cfg, Config::default());
    assert_eq!(warnings.len(), 3);

    // Partial corruption: valid keys preserved, malformed line and bad bool/dir skipped
    let partial = "\
[Settings]
theme=light
watch_vnc=maybe
watch_ssh=true
malformed_line_without_equals
encrypt_dirs=/tmp/keep_one;/tmp/keep_two
";
    fs::write(&paths.settings_file, partial).unwrap();
    assert!(matches!(
        Config::load(&paths),
        Err(ConfigError::Parse { .. })
    ));

    let (cfg2, warnings2) = Config::load_with_fallback(&paths).expect("partial fallback");
    assert_eq!(cfg2.theme, ThemeMode::Light);
    assert!(cfg2.watch_vnc);
    assert!(cfg2.watch_ssh);
    // The preset keeps its default, Relaxed.
    assert_eq!(cfg2.preset, SecurityPreset::Relaxed);
    assert_eq!(
        cfg2.encrypt_dirs,
        vec![
            PathBuf::from("/tmp/keep_one"),
            PathBuf::from("/tmp/keep_two")
        ]
    );
    assert_eq!(warnings2.len(), 2);

    // Control byte in encrypt_dirs rejected by strict load, recovered by fallback
    fs::write(
        &paths.settings_file,
        "theme=light\nencrypt_dirs=/tmp/bad\rkey=1\n",
    )
    .unwrap();
    assert!(matches!(
        Config::load(&paths),
        Err(ConfigError::Parse { .. })
    ));
    let (cfg3, warnings3) = Config::load_with_fallback(&paths).expect("ctrl fallback");
    assert_eq!(cfg3.theme, ThemeMode::Light);
    assert!(cfg3.encrypt_dirs.is_empty());
    assert!(!warnings3.is_empty());
}

#[test]
fn config_load_with_fallback_still_refuses_symlinks_and_non_files() {
    // 1. Symlinked settings.ini
    let tmp = TestDir::new("cfg_fb_sym_file");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    fs::create_dir_all(&paths.config_dir).unwrap();
    let victim = tmp.path().join("victim.ini");
    fs::write(&victim, b"theme=light\n").unwrap();
    symlink(&victim, &paths.settings_file).unwrap();

    assert!(matches!(
        Config::load_with_fallback(&paths),
        Err(ConfigError::SymlinkDetected(_))
    ));

    // 2. Symlinked ~/.config intermediate dir
    let tmp2 = TestDir::new("cfg_fb_sym_anc");
    let paths2 = AppPaths::from_home(tmp2.path().to_path_buf());
    let real_dot_cfg = tmp2.path().join("real_dot_cfg");
    fs::create_dir_all(real_dot_cfg.join("sauron")).unwrap();
    fs::write(real_dot_cfg.join("sauron/settings.ini"), b"theme=light\n").unwrap();
    symlink(&real_dot_cfg, tmp2.path().join(".config")).unwrap();

    assert!(matches!(
        Config::load_with_fallback(&paths2),
        Err(ConfigError::SymlinkDetected(_))
    ));
    assert!(matches!(
        Config::default().save_atomic(&paths2),
        Err(ConfigError::SymlinkDetected(_))
    ));

    // 3. settings.ini is a directory -> NotARegularFile
    let tmp3 = TestDir::new("cfg_fb_dir_file");
    let paths3 = AppPaths::from_home(tmp3.path().to_path_buf());
    fs::create_dir_all(&paths3.settings_file).unwrap();
    assert!(matches!(
        Config::load_with_fallback(&paths3),
        Err(ConfigError::NotARegularFile(_))
    ));
}

#[test]
fn monitor_switch_and_custom_port_persist_independently_of_preset() {
    let tmp = TestDir::new("custom_rule");
    let paths = AppPaths::from_home(tmp.path().to_path_buf());
    let mut cfg = Config {
        monitoring: false,
        ..Config::default()
    };
    cfg.custom_ports.insert(2000, "VNC · lab".into());
    cfg.apply_preset(SecurityPreset::Normal);
    cfg.save_atomic(&paths).unwrap();
    let saved = Config::load(&paths).unwrap();
    assert!(!saved.monitoring);
    assert_eq!(saved.theme, ThemeMode::System);
    assert_eq!(saved.custom_ports, cfg.custom_ports);
}
