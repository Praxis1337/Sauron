use super::{
    calc::{active_secs_in_window, compute_snapshot, session_totals},
    format_hm,
    seat::{current_unix_secs, LocalSession},
    seat::{parse_seat42_json, seat42_matches_session, wtmp_latest_login},
    store::{decode_session, encode_session, Store},
    watcher::{lock_for_sleep, open_session, slept, sync_locks, StartOver, Started, Stop},
    DayStatus, LogoutKind, SegmentKind, SessionRecord, Source,
};
use chrono::{Local, NaiveDate, TimeZone};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

fn temp_dir(label: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "sauron-logtime-test-{}-{label}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn parses_campus_seat42_json_with_closed_and_open_intervals() {
    let raw = r#"{"session": "c36", "username": "student", "uid": 101750, "display": ":0", "locked": true, "intervals": [[1795850000.25, 1795851800.9], [1795862513.829659, null]]}"#;
    let parsed = parse_seat42_json(raw).expect("valid seat0.json");
    assert_eq!(parsed.session, "c36");
    assert_eq!(parsed.username, "student");
    assert_eq!(parsed.uid, 101750);
    assert_eq!(parsed.display, ":0");
    assert!(parsed.locked);
    assert_eq!(
        parsed.intervals,
        vec![(1_795_850_000, Some(1_795_851_800)), (1_795_862_513, None)]
    );

    let unlocked = r#"{"session":"c12","username":"student","uid":101750,"display":":0","locked":false,"intervals":[]}"#;
    let u = parse_seat42_json(unlocked).expect("empty intervals");
    assert!(!u.locked);
    assert!(u.intervals.is_empty());
}

#[test]
fn subtracts_locked_intervals_and_builds_today_segments() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(); // Thursday
    let at = |h, m| {
        Local
            .from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap())
            .earliest()
            .unwrap()
            .timestamp()
    };

    let rec = SessionRecord {
        id: "c2r9p5-c36-1".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: at(9, 0),
        last_seen_at: at(14, 0),
        logout_at: None,
        logout_kind: None,
        // Locked 11:00..12:00 (1h) and 13:00..13:30 (30m)
        locks: vec![(at(11, 0), Some(at(12, 0))), (at(13, 0), Some(at(13, 30)))],
    };

    let (active, locked, gross) = session_totals(&rec, at(14, 0));
    assert_eq!(gross, 5 * 3600);
    assert_eq!(locked, 90 * 60);
    assert_eq!(active, 3 * 3600 + 30 * 60);
    assert_eq!(format_hm(active, true), "3h 30m");

    let snap = compute_snapshot(&[], Some(&rec), at(14, 0), PathBuf::new(), None);
    assert_eq!(snap.today_secs, 3 * 3600 + 30 * 60);
    assert_eq!(snap.today_locked_secs, 90 * 60);
    assert_eq!(snap.today_first_start, Some(at(9, 0)));
    assert_eq!(snap.today_segments.len(), 5);
    assert_eq!(snap.today_segments[0].kind, SegmentKind::InUse);
    assert_eq!(snap.today_segments[1].kind, SegmentKind::Locked);
    assert_eq!(snap.today_segments[2].kind, SegmentKind::InUse);
    assert_eq!(snap.today_segments[3].kind, SegmentKind::Locked);
    assert_eq!(snap.today_segments[4].kind, SegmentKind::InUse);
}

#[test]
fn splits_overnight_sessions_across_midnight_without_losing_seconds() {
    let d1 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap(); // Wednesday
    let d2 = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(); // Thursday
    let t_login = Local
        .from_local_datetime(&d1.and_hms_opt(22, 0, 0).unwrap())
        .earliest()
        .unwrap()
        .timestamp();
    let t_logout = Local
        .from_local_datetime(&d2.and_hms_opt(2, 0, 0).unwrap())
        .earliest()
        .unwrap()
        .timestamp();

    let rec = SessionRecord {
        id: "c2r9p5-c1-1".into(),
        host: "c2r9p5".into(),
        session: "c1".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: t_login,
        last_seen_at: t_logout,
        logout_at: Some(t_logout),
        logout_kind: Some(LogoutKind::Graceful),
        locks: Vec::new(),
    };

    let snap = compute_snapshot(&[rec], None, t_logout + 60, PathBuf::new(), None);
    // Thursday gets 2h (00:00..02:00), Wednesday gets 2h (22:00..24:00), week gets 4h total.
    assert_eq!(snap.today_secs, 2 * 3600);
    assert_eq!(snap.week_days[2], 2 * 3600); // Wed
    assert_eq!(snap.week_days[3], 2 * 3600); // Thu
    assert_eq!(snap.week_secs, 4 * 3600);
}

#[test]
fn merges_overlapping_sessions_across_posts_without_double_counting() {
    let s1 = SessionRecord {
        id: "a".into(),
        host: "c2r9p5".into(),
        session: "c1".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 1_000,
        last_seen_at: 3_000,
        logout_at: Some(3_000),
        logout_kind: Some(LogoutKind::Graceful),
        locks: Vec::new(),
    };
    let s2 = SessionRecord {
        id: "b".into(),
        host: "c2r9p9".into(),
        session: "c2".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 2_000,
        last_seen_at: 4_000,
        logout_at: Some(4_000),
        logout_kind: Some(LogoutKind::Graceful),
        locks: Vec::new(),
    };
    // Union of [1000, 3000] and [2000, 4000] is [1000, 4000] = 3000s, not 4000s.
    assert_eq!(active_secs_in_window(&[s1, s2], 0, 5_000), 3_000);
}

#[test]
fn switching_posts_while_locked_preserves_exact_active_time() {
    let tmp = temp_dir("switch-locked");
    let store = Store::open(&tmp).unwrap();

    // User logged in at 10_000 on c2r9p5, worked 3600s, locked at 13_600, then walked to c2r9p9 at 15_000.
    let mut post_a = SessionRecord {
        id: "c2r9p5-c36-10000".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 13_600,
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };
    store.log_login(&post_a).unwrap();
    sync_locks(
        &store,
        &mut post_a,
        Source::Campus42Lock,
        true,
        &[(13_600, None)],
        13_600,
    );
    store.save_open(&post_a).unwrap();

    // Post B (c2r9p9) starts at 15_000 ("Force login here").
    let closed = store.reconcile_stale(
        "c2r9p9",
        "c12",
        "student1",
        15_000,
        Path::new("/nonexistent"),
    );
    assert_eq!(closed.len(), 1);
    let rec = &closed[0];
    assert_eq!(rec.logout_kind, Some(LogoutKind::SwitchWhileLocked));
    assert_eq!(rec.logout_at, Some(15_000));
    let (active, locked, gross) = session_totals(rec, 15_000);
    assert_eq!(active, 3_600, "exact 1h active time before lock preserved");
    assert_eq!(locked, 1_400);
    assert_eq!(gross, 5_000);

    let log_txt = fs::read_to_string(&store.events_log).unwrap();
    assert!(log_txt.contains("LOGIN "));
    assert!(log_txt.contains("LOCK  "));
    assert!(log_txt.contains("kind=switch_while_locked"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn switching_posts_while_active_uses_last_fsync_heartbeat() {
    let tmp = temp_dir("switch-active");
    let store = Store::open(&tmp).unwrap();

    let post_a = SessionRecord {
        id: "c2r9p5-c36-10000".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 11_800, // last 20s heartbeat before power cut
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };
    store.save_open(&post_a).unwrap();

    let closed = store.reconcile_stale(
        "c2r9p9",
        "c12",
        "student1",
        20_000,
        Path::new("/nonexistent"),
    );
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].logout_kind, Some(LogoutKind::SwitchWhileActive));
    assert_eq!(closed[0].logout_at, Some(11_800));
    assert_eq!(session_totals(&closed[0], 20_000).0, 1_800);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn same_host_crash_recovers_exact_logout_from_wtmp() {
    let tmp = temp_dir("wtmp-recover");
    let store = Store::open(&tmp).unwrap();

    // Build a synthetic 384-byte Linux x86_64 utmp DEAD_PROCESS record on tty7 at t = 12_345.
    let wtmp = tmp.join("wtmp.bin");
    let mut rec_bytes = [0u8; 384];
    rec_bytes[0..2].copy_from_slice(&8i16.to_le_bytes()); // DEAD_PROCESS = 8
    rec_bytes[8..12].copy_from_slice(b"tty7");
    rec_bytes[340..344].copy_from_slice(&12_345i32.to_le_bytes());
    fs::write(&wtmp, rec_bytes).unwrap();

    let crashed = SessionRecord {
        id: "c2r9p5-c36-10000".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 12_320,
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };
    store.save_open(&crashed).unwrap();

    // Next login on SAME host c2r9p5 in a new session c99:
    let closed = store.reconcile_stale("c2r9p5", "c99", "student1", 15_000, &wtmp);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].logout_kind, Some(LogoutKind::Wtmp));
    assert_eq!(closed[0].logout_at, Some(12_345));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_reused_session_number_does_not_bridge_a_reboot() {
    let tmp = temp_dir("recycled-id");
    let store = Store::open(&tmp).unwrap();
    let wtmp = tmp.join("wtmp");
    let mut boot = [0u8; 384];
    boot[..2].copy_from_slice(&2i16.to_le_bytes());
    boot[340..344].copy_from_slice(&12_345i32.to_le_bytes());
    let mut login = [0u8; 384];
    login[..2].copy_from_slice(&7i16.to_le_bytes());
    login[44..48].copy_from_slice(b"user");
    login[340..344].copy_from_slice(&10_000i32.to_le_bytes());
    fs::write(&wtmp, [login, boot].concat()).unwrap();
    assert_eq!(wtmp_latest_login(&wtmp, "user", 12_000), Some(10_000));
    assert_eq!(wtmp_latest_login(&wtmp, "user", 15_000), None);
    let old = SessionRecord {
        id: "host-c1-10000".into(),
        host: "host".into(),
        session: "c1".into(),
        tty: "tty7".into(),
        source: Source::LogindDbus,
        login_at: 10_000,
        last_seen_at: 12_320,
        logout_at: None,
        logout_kind: None,
        locks: vec![],
    };
    store.save_open(&old).unwrap();
    let closed = store.reconcile_stale("host", "c1", "user", 15_000, &wtmp);
    assert_eq!(closed[0].logout_kind, Some(LogoutKind::Wtmp));
    // When it was last seen, not when the computer came back on.
    assert_eq!(closed[0].logout_at, Some(12_320));
    assert!(store.load_resumable("host", "c1").is_none());
    assert!(store.reopen_if_same_session("host", "c1", 14_900).is_none());
    assert!(store.reopen_if_same_session("host", "c1", 10_000).is_none());

    // With no wtmp, an independently known new login is sufficient.
    fs::remove_file(&wtmp).unwrap();
    store.save_open(&old).unwrap();
    assert!(store
        .reconcile_for_login("host", "c1", Some(10_001), "user", 15_000, &wtmp)
        .is_empty());
    let closed = store.reconcile_for_login("host", "c1", Some(14_900), "user", 15_000, &wtmp);
    assert_eq!(closed[0].logout_at, Some(old.last_seen_at));
    assert!(store.load_resumable("host", "c1").is_none());
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn an_early_wtmp_record_on_the_same_display_is_not_the_logout() {
    let tmp = temp_dir("wtmp-early");
    let store = Store::open(&tmp).unwrap();
    // A greeter's DEAD_PROCESS on :0 with no user, right at login, then the
    // real logout later.
    let record = |t: i32| {
        let mut r = [0u8; 384];
        r[0..2].copy_from_slice(&8i16.to_le_bytes());
        r[8..10].copy_from_slice(b":0");
        r[340..344].copy_from_slice(&t.to_le_bytes());
        r
    };
    let wtmp = tmp.join("wtmp.bin");
    let mut bytes = record(10_000).to_vec();
    bytes.extend_from_slice(&record(13_000));
    fs::write(&wtmp, bytes).unwrap();
    let crashed = SessionRecord {
        id: "c2r9p5-c36-10000".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: ":0".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 12_900,
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };
    store.save_open(&crashed).unwrap();
    let closed = store.reconcile_stale("c2r9p5", "c99", "student1", 15_000, &wtmp);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].logout_at, Some(13_000));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn resumes_same_ongoing_session_across_app_restart_without_fake_logout() {
    let tmp = temp_dir("resume");
    let store = Store::open(&tmp).unwrap();

    let ongoing = SessionRecord {
        id: "c2r9p5-c36-10000".into(),
        host: "c2r9p5".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 10_500,
        logout_at: None,
        logout_kind: None,
        locks: vec![(10_200, Some(10_300))],
    };
    let encoded = encode_session(&ongoing);
    assert_eq!(decode_session(&encoded).as_ref(), Some(&ongoing));
    store.save_open(&ongoing).unwrap();

    // Restarting inside SAME (c2r9p5, c36) must NOT close it!
    let closed = store.reconcile_stale(
        "c2r9p5",
        "c36",
        "student1",
        10_510,
        Path::new("/nonexistent"),
    );
    assert!(closed.is_empty());
    let resumed = store.load_resumable("c2r9p5", "c36").expect("still open");
    assert_eq!(resumed, ongoing);

    // Calibration reference roundtrip
    store.save_admin_month_mins("2026-11", Some(4325)).unwrap();
    assert_eq!(store.load_admin_month_mins("2026-11"), Some(4325));
    store.save_admin_month_mins("2026-11", None).unwrap();
    assert_eq!(store.load_admin_month_mins("2026-11"), None);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn refuses_symlink_logtime_directory() {
    let tmp = temp_dir("symlink");
    let target = tmp.join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    symlink(&target, tmp.join("logtime")).unwrap();
    assert!(Store::open(&tmp).is_err());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn custom_week_start_marks_untracked_past_days_without_diluting_average() {
    // Saturday 2026-11-28: student's week starts on Sunday (`week_start = 6`).
    // Sauron was only installed today (Saturday), with 1h 34m logged today.
    let sat = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let t_login = Local
        .from_local_datetime(&sat.and_hms_opt(10, 0, 0).unwrap())
        .earliest()
        .unwrap()
        .timestamp();
    let t_now = t_login + (94 * 60); // 1h 34m

    let today_rec = SessionRecord {
        id: "c2r1p8-c36-1".into(),
        host: "c2r1p8".into(),
        session: "c36".into(),
        tty: "tty7".into(),
        source: Source::Campus42Lock,
        login_at: t_login,
        last_seen_at: t_now,
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };

    let snap = compute_snapshot(&[], Some(&today_rec), t_now, PathBuf::new(), None);
    let sun_week = snap.week_for(6); // Sunday..Saturday
    assert_eq!(sun_week.slots[0].weekday, 6); // Sun
    assert_eq!(sun_week.slots[6].weekday, 5); // Sat (today)
    for slot in &sun_week.slots[0..6] {
        assert_eq!(slot.status, DayStatus::Untracked);
        assert_eq!(slot.active_secs, 0);
    }
    assert_eq!(sun_week.slots[6].status, DayStatus::Today);
    assert_eq!(sun_week.slots[6].active_secs, 94 * 60);
    assert!(sun_week.has_untracked_past);
    assert_eq!(sun_week.total_secs, 94 * 60);
    // Average only divides by tracked days (1), not 7 untracked days!
    assert_eq!(sun_week.avg_secs, 94 * 60);

    // If the week starts on Saturday (`week_start = 5`), today is slot 0 and Sun..Fri are Upcoming!
    let sat_week = snap.week_for(5);
    assert_eq!(sat_week.slots[0].status, DayStatus::Today);
    assert!(!sat_week.has_untracked_past);
    for slot in &sat_week.slots[1..7] {
        assert_eq!(slot.status, DayStatus::Upcoming);
    }
}

#[test]
fn rejects_stale_seat42_from_other_user_or_previous_own_session() {
    let prev_user = parse_seat42_json(
        r#"{"session": "c24", "username": "someone", "uid": 101806, "display": ":0", "locked": true, "intervals": [[1795860000, null]]}"#,
    )
    .unwrap();
    assert!(!seat42_matches_session(&prev_user, 101750, Some("c26")));
    assert!(!seat42_matches_session(&prev_user, 101750, None));

    // Same UID, but stale session left over from an earlier login on this post.
    let stale_own = parse_seat42_json(
        r#"{"session": "c24", "username": "student", "uid": 101750, "display": ":0", "locked": true, "intervals": [[1795860000, null]]}"#,
    )
    .unwrap();
    assert!(!seat42_matches_session(&stale_own, 101750, Some("c26")));

    // Once the user locks in the new session, session ID matches and 42-lock activates.
    let current_own = parse_seat42_json(
        r#"{"session": "c26", "username": "student", "uid": 101750, "display": ":0", "locked": true, "intervals": [[1795875000, null]]}"#,
    )
    .unwrap();
    assert!(seat42_matches_session(&current_own, 101750, Some("c26")));
}

#[test]
fn wtmp_logout_matches_display_id_and_ignores_other_users() {
    let tmp = temp_dir("wtmp-display");
    let store = Store::open(&tmp).unwrap();

    // Two 384-byte x86_64 utmp DEAD_PROCESS records:
    // 1) Another user (`other`) on tty7 / :0 at t = 11_000 (must be ignored).
    // 2) Our user (`student1`) on tty7 with ut_id = ":0" & ut_host = ":0" at t = 12_500.
    let wtmp = tmp.join("wtmp.bin");
    let mut buf = Vec::new();
    let mut rec_other = [0u8; 384];
    rec_other[0..2].copy_from_slice(&8i16.to_le_bytes());
    rec_other[8..12].copy_from_slice(b"tty7");
    rec_other[40..42].copy_from_slice(b":0");
    rec_other[44..49].copy_from_slice(b"other");
    rec_other[76..78].copy_from_slice(b":0");
    rec_other[340..344].copy_from_slice(&11_000i32.to_le_bytes());
    buf.extend_from_slice(&rec_other);

    let mut rec_own = [0u8; 384];
    rec_own[0..2].copy_from_slice(&8i16.to_le_bytes());
    rec_own[8..12].copy_from_slice(b"tty7");
    rec_own[40..42].copy_from_slice(b":0");
    rec_own[44..52].copy_from_slice(b"student1");
    rec_own[76..78].copy_from_slice(b":0");
    rec_own[340..344].copy_from_slice(&12_500i32.to_le_bytes());
    buf.extend_from_slice(&rec_own);
    fs::write(&wtmp, buf).unwrap();

    // loginctl leaves TTY empty on X11 posts, so rec.tty is ":0".
    let crashed = SessionRecord {
        id: "c2r7p8-c8-10000".into(),
        host: "c2r7p8".into(),
        session: "c8".into(),
        tty: ":0".into(),
        source: Source::Campus42Lock,
        login_at: 10_000,
        last_seen_at: 12_480,
        logout_at: None,
        logout_kind: None,
        locks: Vec::new(),
    };
    store.save_open(&crashed).unwrap();

    let closed = store.reconcile_stale("c2r7p8", "c10", "student1", 15_000, &wtmp);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].logout_kind, Some(LogoutKind::Wtmp));
    assert_eq!(closed[0].logout_at, Some(12_500));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn archive_deduplicates_jitter_and_reopens_same_session_cleanly() {
    let tmp = temp_dir("dedup-reopen");
    let store = Store::open(&tmp).unwrap();

    let first = SessionRecord {
        id: "c2r7p8-c8-1795873097".into(),
        host: "c2r7p8".into(),
        session: "c8".into(),
        tty: ":0".into(),
        source: Source::Campus42Lock,
        login_at: 1_795_873_097,
        last_seen_at: 1_795_875_000,
        logout_at: Some(1_795_875_000),
        logout_kind: Some(LogoutKind::Graceful),
        locks: Vec::new(),
    };
    store.archive_closed(&first).unwrap();

    // Same `(host, session)` with 1s login_at jitter and full locks replaces old row.
    let second = SessionRecord {
        id: "c2r7p8-c8-1795873096".into(),
        host: "c2r7p8".into(),
        session: "c8".into(),
        tty: ":0".into(),
        source: Source::Campus42Lock,
        login_at: 1_795_873_096,
        last_seen_at: 1_795_879_499,
        logout_at: Some(1_795_879_499),
        logout_kind: Some(LogoutKind::Graceful),
        locks: vec![(1_795_874_000, Some(1_795_875_000))],
    };
    store.archive_closed(&second).unwrap();

    let archived = store.load_recent_archived(1_795_880_000);
    assert_eq!(archived.len(), 1, "jitter duplicate must be replaced");
    assert_eq!(archived[0].id, second.id);

    // Reopening the same ongoing session pulls it back out of archive cleanly.
    let reopened = store
        .reopen_if_same_session("c2r7p8", "c8", 1_795_873_096)
        .expect("reopens prematurely archived session");
    assert!(reopened.logout_at.is_none());
    assert!(reopened.logout_kind.is_none());
    assert_eq!(reopened.locks.len(), 1);
    assert!(store.load_recent_archived(1_795_880_000).is_empty());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn compute_snapshot_deduplicates_stale_row_so_locks_are_not_masked() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let at = |h, m| {
        Local
            .from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap())
            .earliest()
            .unwrap()
            .timestamp()
    };

    // Stale duplicate row (1s jitter, missing lock) + newer complete row (with 30m lock).
    let stale = SessionRecord {
        id: "c2r7p8-c8-1".into(),
        host: "c2r7p8".into(),
        session: "c8".into(),
        tty: ":0".into(),
        source: Source::LogindDbus,
        login_at: at(10, 0) + 1,
        last_seen_at: at(11, 0),
        logout_at: Some(at(11, 0)),
        logout_kind: Some(LogoutKind::Graceful),
        locks: Vec::new(),
    };
    let latest = SessionRecord {
        id: "c2r7p8-c8-2".into(),
        host: "c2r7p8".into(),
        session: "c8".into(),
        tty: ":0".into(),
        source: Source::Campus42Lock,
        login_at: at(10, 0),
        last_seen_at: at(12, 0),
        logout_at: Some(at(12, 0)),
        logout_kind: Some(LogoutKind::Graceful),
        locks: vec![(at(10, 30), Some(at(11, 0)))],
    };

    let snap = compute_snapshot(&[stale, latest], None, at(12, 5), PathBuf::new(), None);
    assert_eq!(snap.today_locked_secs, 30 * 60);
    assert_eq!(snap.today_secs, 90 * 60);
}

#[test]
fn calendar_and_previous_week_keep_older_sessions_across_new_year() {
    let at = |y, m, d| {
        Local
            .with_ymd_and_hms(y, m, d, 9, 0, 0)
            .earliest()
            .unwrap()
            .timestamp()
    };
    let day = |start: i64| SessionRecord {
        id: format!("post-{start}"),
        host: "post".into(),
        session: start.to_string(),
        tty: "tty1".into(),
        source: Source::Heartbeat,
        login_at: start,
        last_seen_at: start + 7200,
        logout_at: Some(start + 7200),
        logout_kind: Some(LogoutKind::Graceful),
        locks: vec![(start + 900, Some(start + 1800))],
    };
    let records = [day(at(2026, 12, 1)), day(at(2026, 12, 19))];
    let end = compute_snapshot(&records, None, at(2026, 12, 31), PathBuf::new(), None);
    assert_eq!(end.timelines[30].active_secs, 6300);
    assert_eq!(end.timelines[30].locked_secs, 900);
    assert_eq!(end.month_secs, 12600);
    assert_eq!(end.week_secs, 0);
    let start = compute_snapshot(&records, None, at(2027, 1, 1), PathBuf::new(), None);
    assert_eq!(start.timelines[13].segments.len(), 3);
    assert_eq!(start.timelines[13].active_secs, 6300);
    // All of last month there's room for, not only its last two weeks.
    let later = compute_snapshot(&records, None, at(2026, 12, 31), PathBuf::new(), None);
    assert_eq!(later.timelines[12].active_secs, 6300);
    let tenth = compute_snapshot(&records, None, at(2027, 1, 10), PathBuf::new(), None);
    assert_eq!(tenth.timelines[22].active_secs, 6300);
    assert_eq!(start.month_secs, 0);
}

#[test]
fn today_needs_its_share_of_what_the_week_still_needs() {
    // Monday start, today Monday after five days: 10h 07m so far, 10m today.
    let mut days = [(0u64, false); 7];
    days[0] = (600, true);
    days[1] = (5 * 3600, true);
    days[2] = (4 * 3600 + 57 * 60, true);
    let week = super::WeekView::from_days(0, 2, days);
    // 30h goal: 19h 53m + today's 10m left over today and tomorrow.
    assert_eq!(
        week.today_need(30 * 3600, false),
        Some((20 * 3600 + 3 * 60) / 2 / 60 * 60 + 60)
    );
    // Goal already reached before today: nothing needed.
    assert_eq!(week.today_need(5 * 3600, false), None);
    // The last day of the week needs everything that's left.
    let last = super::WeekView::from_days(1, 2, [(0, false); 7]);
    assert_eq!(last.today_need(3600, false), Some(3600));
    // Weekdays only: Monday and Tuesday share it the same; a Saturday gets
    // nothing, and Friday carries all that's left.
    assert_eq!(
        week.today_need(30 * 3600, true),
        week.today_need(30 * 3600, false)
    );
    let saturday = super::WeekView::from_days(5, 0, [(0, false); 7]);
    assert_eq!(saturday.today_need(3600, true), None);
    let friday = super::WeekView::from_days(4, 0, [(0, false); 7]);
    assert_eq!(friday.today_need(3600, true), Some(3600));
    assert_eq!(friday.today_need(3 * 3600, false), Some(3600));
}

#[test]
fn the_logout_flush_is_registered_even_when_log_time_cannot_keep_records() {
    // Log time's folder can't be made (a file stands in its way): the
    // watcher doesn't start, but the encrypted folders must still be
    // flushed when the session ends.
    let home =
        std::env::temp_dir().join(format!("sauron-logtime-unopenable-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let paths = crate::config::AppPaths::from_home(home.clone());
    std::fs::create_dir_all(paths.data_dir.parent().unwrap()).unwrap();
    std::fs::write(&paths.data_dir, "not a folder").unwrap();
    crate::shutdown::forget("logtime");
    assert!(super::watcher::watch(paths, "someone".into(), |_, _| ()).is_err());
    let registered = crate::shutdown::registered("logtime");
    // Never run it from a test: it would flush and unmount for real.
    crate::shutdown::forget("logtime");
    std::fs::remove_dir_all(&home).unwrap();
    assert!(registered);
}

/// The session the watcher's first probe finds, an hour old.
fn probed(now: i64) -> LocalSession {
    LocalSession {
        host: "c1r2p3".into(),
        session: "c7".into(),
        tty: "tty2".into(),
        login_at: now - 3600,
        login_known: true,
        source: Source::LogindDbus,
        locked: false,
        intervals: Vec::new(),
    }
}

#[test]
fn a_logout_during_the_first_probe_still_records_the_session_closed_gracefully() {
    let tmp = temp_dir("start-logout");
    let store = Store::open(&tmp).unwrap();
    let now = current_unix_secs();
    let probe = probed(now);
    let stop = Stop {
        stopped: true,
        logged_out: true,
    };
    let none = Path::new("/nonexistent");
    assert_eq!(open_session(&store, &probe, "me", now, stop, none), None);
    // Nothing left open; archived as a graceful logout, LOGIN and LOGOUT
    // both in the events.
    assert_eq!(store.load_resumable(&probe.host, &probe.session), None);
    let archived = store.load_recent_archived(now);
    assert_eq!(archived.len(), 1, "{archived:?}");
    assert_eq!(archived[0].login_at, probe.login_at);
    assert_eq!(archived[0].logout_kind, Some(LogoutKind::Graceful));
    assert!(archived[0].logout_at.is_some_and(|t| t >= now));
    let events = fs::read_to_string(&store.events_log).unwrap();
    assert!(events.contains("LOGIN"), "{events}");
    assert!(events.contains("LOGOUT"), "{events}");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_logout_during_the_first_probe_after_a_restart_closes_the_resumed_session() {
    let tmp = temp_dir("start-logout-resume");
    let store = Store::open(&tmp).unwrap();
    let now = current_unix_secs();
    let probe = probed(now);
    // The copy before an update's restart left its checkpoint open.
    let before = open_session(
        &store,
        &probe,
        "me",
        now - 60,
        Stop::default(),
        Path::new("/x"),
    )
    .expect("watching");
    let stop = Stop {
        stopped: true,
        logged_out: true,
    };
    assert_eq!(
        open_session(&store, &probe, "me", now, stop, Path::new("/x")),
        None
    );
    let archived = store.load_recent_archived(now);
    assert_eq!(archived.len(), 1, "{archived:?}");
    assert_eq!(archived[0].id, before.id);
    assert_eq!(archived[0].logout_kind, Some(LogoutKind::Graceful));
    let events = fs::read_to_string(&store.events_log).unwrap();
    assert_eq!(events.matches("LOGIN").count(), 1, "{events}");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_quit_during_the_first_probe_writes_nothing() {
    let tmp = temp_dir("start-quit");
    let store = Store::open(&tmp).unwrap();
    let now = current_unix_secs();
    let probe = probed(now);
    let quit = Stop {
        stopped: true,
        logged_out: false,
    };
    assert_eq!(
        open_session(&store, &probe, "me", now, quit, Path::new("/x")),
        None
    );
    assert_eq!(store.load_resumable(&probe.host, &probe.session), None);
    assert!(store.load_recent_archived(now).is_empty());
    assert!(fs::read_to_string(&store.events_log)
        .unwrap_or_default()
        .is_empty());
    // Not stopped: the session is recorded and stays open.
    let rec = open_session(&store, &probe, "me", now, Stop::default(), Path::new("/x"));
    let rec = rec.expect("watching");
    assert_eq!(store.load_resumable(&probe.host, &probe.session), Some(rec));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn the_logout_flush_waits_for_a_watcher_still_starting_but_not_forever() {
    use std::{sync::Arc, time::Duration};
    let started = Arc::new(Started::default());
    assert!(!started.wait(Duration::from_millis(50)), "not started yet");
    // However its start ends (here: the thread's end), the wait ends.
    let over = StartOver(Arc::clone(&started));
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(over);
    });
    assert!(started.wait(Duration::from_secs(10)));
    thread.join().unwrap();
    assert!(started.wait(Duration::ZERO), "and stays over");
}

#[test]
fn saving_says_when_room_runs_out_and_when_it_fails() {
    use super::Saving::{self, *};
    let mb = |n: u64| Some(n << 20);
    assert_eq!(Saving::of(false, mb(500), Fine), Fine);
    assert_eq!(Saving::of(false, mb(30), Fine), Low);
    // It doesn't go back and forth around the limit.
    assert_eq!(Saving::of(false, mb(70), Fine), Fine);
    assert_eq!(Saving::of(false, mb(70), Low), Low);
    assert_eq!(Saving::of(false, mb(200), Low), Fine);
    assert_eq!(Saving::of(true, Some(0), Low), Full);
    assert_eq!(Saving::of(true, mb(500), Fine), Failed);
    assert_eq!(Saving::of(true, None, Fine), Failed);
    assert!(Full.losing() && Failed.losing() && !Low.losing() && !Fine.losing());
}

#[test]
fn time_the_computer_was_off_after_a_power_cut_is_not_active() {
    let record = |kind: i16, line: &str, t: i64| {
        let mut r = [0u8; 384];
        r[..2].copy_from_slice(&kind.to_le_bytes());
        r[8..8 + line.len()].copy_from_slice(line.as_bytes());
        r[340..344].copy_from_slice(&(t as i32).to_le_bytes());
        r
    };
    // Four hours of use, then on again 14 hours later.
    let (login, seen) = (1_797_256_800, 1_797_271_200);
    let boot = seen + 14 * 3600;
    let run = |wtmp: &[[u8; 384]], locked: Option<i64>| {
        let tmp = temp_dir("power-cut");
        let store = Store::open(&tmp).unwrap();
        let old = SessionRecord {
            id: "c2r3p1-c4".into(),
            host: "c2r3p1".into(),
            session: "c4".into(),
            tty: "tty7".into(),
            source: Source::Campus42Lock,
            login_at: login,
            last_seen_at: seen,
            logout_at: None,
            logout_kind: None,
            locks: locked.map(|at| (at, None)).into_iter().collect(),
        };
        store.save_open(&old).unwrap();
        let path = tmp.join("wtmp");
        fs::write(&path, wtmp.concat()).unwrap();
        let closed = store.reconcile_stale("c2r3p1", "c2", "me", boot + 120, &path);
        fs::remove_dir_all(tmp).unwrap();
        let end = closed[0].logout_at.unwrap();
        assert_eq!(closed[0].logout_kind, Some(LogoutKind::Wtmp));
        (end, session_totals(&closed[0], end).0)
    };
    let four_hours = 4 * 3600;
    let on_again = record(2, "~", boot);
    assert_eq!(run(&[on_again], None), (seen, four_hours));
    // Locked for the last hour.
    assert_eq!(run(&[on_again], Some(seen - 3600)).1, four_hours - 3600);
    // A logout that was recorded keeps its own time.
    let logout = record(8, "tty7", seen + 9);
    assert_eq!(run(&[logout, on_again], None), (seen + 9, four_hours + 9));
}

#[test]
fn time_asleep_is_not_active_without_the_campus_lock_file() {
    use std::time::{Duration, Instant};
    let tmp = temp_dir("asleep");
    let store = Store::open(&tmp).unwrap();
    // An hour of use, then eight asleep.
    let (login, last, woke) = (100_000, 103_600, 132_400);
    let fresh = |source| SessionRecord {
        id: "laptop-c4".into(),
        host: "laptop".into(),
        session: "c4".into(),
        tty: "tty2".into(),
        source,
        login_at: login,
        last_seen_at: last,
        logout_at: None,
        logout_kind: None,
        locks: vec![],
    };
    for (locked, lock) in [(true, (last, None)), (false, (last, Some(woke)))] {
        let mut rec = fresh(Source::LogindDbus);
        assert!(lock_for_sleep(&store, &mut rec, Source::LogindDbus, last));
        sync_locks(&store, &mut rec, Source::LogindDbus, locked, &[], woke);
        assert_eq!(rec.locks, [lock]);
        assert_eq!(session_totals(&rec, woke).0, 3600);
    }
    // Locked before it slept, that lock goes on; the campus file knows best.
    let mut rec = fresh(Source::LogindDbus);
    rec.locks.push((last - 60, None));
    assert!(!lock_for_sleep(&store, &mut rec, Source::LogindDbus, last));
    let mut campus = fresh(Source::Campus42Lock);
    assert!(!lock_for_sleep(
        &store,
        &mut campus,
        Source::Campus42Lock,
        last
    ));
    fs::remove_dir_all(tmp).unwrap();

    // Asleep is what the boot clock counts and the other one doesn't.
    let (at, booted) = (Instant::now(), Duration::from_secs(500));
    let after = |awake, asleep| {
        let awake = Duration::from_secs(awake);
        (0, at + awake, booted + awake + Duration::from_secs(asleep))
    };
    assert!(!slept(&(0, at, booted), &after(2, 0)));
    assert!(!slept(&(0, at, booted), &after(60, 0)), "only slow");
    assert!(slept(&(0, at, booted), &after(2, 28_800)));
}

/// Sauron restarted after the correction.
#[test]
fn a_corrected_clock_corrects_the_session_on_restart() {
    let tmp = temp_dir("clock-restart");
    let store = Store::open(&tmp).unwrap();
    let at = Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap();
    let now = Local
        .from_local_datetime(&at)
        .earliest()
        .unwrap()
        .timestamp();
    let none = Path::new("/nonexistent");
    // The clock an hour ahead; then right, a minute later.
    let mut probe = probed(now);
    probe.login_at = now + 3600 - 60;
    open_session(&store, &probe, "me", now + 3600, Stop::default(), none).unwrap();
    probe.login_at = now - 60;
    let rec = open_session(&store, &probe, "me", now + 60, Stop::default(), none).unwrap();
    let snap = compute_snapshot(&[], Some(&rec), now + 1800, PathBuf::new(), None);
    assert!((1850..=1870).contains(&snap.today_secs));
    let _ = fs::remove_dir_all(&tmp);
    assert!((rec.login_at - probe.login_at).abs() <= 10);
}

#[test]
fn a_clock_moved_between_two_looks_is_noticed() {
    use super::watcher::stepped;
    use std::time::{Duration, Instant};
    let at = |wall: i64, booted: u64| (wall, Instant::now(), Duration::from_secs(booted));
    let was = at(1_000_000, 500);
    // An hour's sleep, or a clock a little off, isn't a correction.
    assert_eq!(stepped(&was, &at(1_003_600, 4_100)), 0);
    assert_eq!(stepped(&was, &at(1_000_013, 510)), 0);
    assert_eq!(stepped(&was, &at(1_000_010 - 3600, 510)), -3600);
    assert_eq!(stepped(&was, &at(1_000_010 + 3600, 510)), 3600);
}
