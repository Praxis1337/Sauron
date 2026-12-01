//! Pure interval math for Log Time:
//! - Subtracts locked intervals from `[login_at, end_at]`
//! - Merges overlapping active intervals across multiple posts (no double-counting)
//! - Splits intervals cleanly across local calendar midnights (`00:00`)
//! - Computes Today, This Week (`Mon..Sun` + daily average), This Month,
//!   Today's segmented timeline (`InUse` / `Locked`), and chronological `SessionEvent`s

use super::{
    DayBreakdown, DayTimeline, EventKind, SegmentKind, SessionEvent, SessionRecord, Snapshot,
    Source, TimelineSegment,
};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use std::{collections::BTreeSet, path::PathBuf};

/// Return `(active_secs, locked_secs, gross_secs)` for a single session up to `now`.
pub fn session_totals(rec: &SessionRecord, now: i64) -> (u64, u64, u64) {
    let end = rec.logout_at.unwrap_or(now).max(rec.login_at);
    if end <= rec.login_at {
        return (0, 0, 0);
    }
    let gross = (end - rec.login_at) as u64;
    let locked = merged_len(&clipped_locks(rec, rec.login_at, end));
    let active = gross.saturating_sub(locked);
    (active, locked, gross)
}

fn clipped_locks(rec: &SessionRecord, win_start: i64, win_end: i64) -> Vec<(i64, i64)> {
    let sess_end = rec.logout_at.unwrap_or(win_end).max(rec.login_at);
    let lo = win_start.max(rec.login_at);
    let hi = win_end.min(sess_end);
    if hi <= lo {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &(s, e_opt) in &rec.locks {
        let e = e_opt.unwrap_or(sess_end);
        let cs = s.max(lo);
        let ce = e.min(hi);
        if ce > cs {
            out.push((cs, ce));
        }
    }
    merge_intervals(out)
}

/// Active `[start, end)` intervals of one session clipped to `[win_start, win_end)`.
fn session_active_intervals(rec: &SessionRecord, win_start: i64, win_end: i64) -> Vec<(i64, i64)> {
    let sess_end = rec.logout_at.unwrap_or(win_end).max(rec.login_at);
    let lo = win_start.max(rec.login_at);
    let hi = win_end.min(sess_end);
    if hi <= lo {
        return Vec::new();
    }
    let locks = clipped_locks(rec, lo, hi);
    subtract_intervals((lo, hi), &locks)
}

pub fn merge_intervals(mut ivs: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ivs.retain(|(s, e)| e > s);
    if ivs.len() <= 1 {
        return ivs;
    }
    ivs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(ivs.len());
    for (s, e) in ivs {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

fn subtract_intervals(whole: (i64, i64), cuts: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut cursor = whole.0;
    for &(cs, ce) in cuts {
        if ce <= cursor {
            continue;
        }
        if cs >= whole.1 {
            break;
        }
        let s = cs.max(cursor);
        if s > cursor {
            out.push((cursor, s));
        }
        cursor = cursor.max(ce.min(whole.1));
    }
    if cursor < whole.1 {
        out.push((cursor, whole.1));
    }
    out
}

fn merged_len(ivs: &[(i64, i64)]) -> u64 {
    ivs.iter().map(|(s, e)| (e - s).max(0) as u64).sum()
}

/// Unioned active seconds across `sessions` within `[win_start, win_end)`.
pub fn active_secs_in_window(sessions: &[SessionRecord], win_start: i64, win_end: i64) -> u64 {
    if win_end <= win_start {
        return 0;
    }
    let mut all = Vec::new();
    for rec in sessions {
        all.extend(session_active_intervals(rec, win_start, win_end));
    }
    merged_len(&merge_intervals(all))
}

fn local_day_bounds(date: NaiveDate) -> Option<(i64, i64)> {
    let start_naive = date.and_hms_opt(0, 0, 0)?;
    let next_naive = date.succ_opt()?.and_hms_opt(0, 0, 0)?;
    let start = Local
        .from_local_datetime(&start_naive)
        .earliest()?
        .timestamp();
    let end = Local
        .from_local_datetime(&next_naive)
        .earliest()?
        .timestamp();
    Some((start, end))
}

/// Build the complete UI `Snapshot` for `sessions` at `now_epoch`.
pub fn compute_snapshot(
    sessions: &[SessionRecord],
    current: Option<&SessionRecord>,
    now_epoch: i64,
    events_log_path: PathBuf,
    admin_month_mins: Option<u64>,
) -> Snapshot {
    // Deduplicate same `(host, session)` records whose `login_at` differs by
    // at most 10s (e.g. legacy records from ±1s monotonic rounding), keeping the
    // most complete/latest one so a stale row can never mask newer locks.
    let mut all: Vec<SessionRecord> = Vec::with_capacity(sessions.len() + 1);
    for rec in sessions {
        if let Some(existing) = all.iter_mut().find(|r| {
            r.id == rec.id
                || super::store::same_session_identity(r, &rec.host, &rec.session, rec.login_at)
        }) {
            if rec.last_seen_at >= existing.last_seen_at {
                *existing = rec.clone();
            }
        } else {
            all.push(rec.clone());
        }
    }
    if let Some(cur) = current {
        if let Some(existing) = all.iter_mut().find(|r| {
            r.id == cur.id
                || super::store::same_session_identity(r, &cur.host, &cur.session, cur.login_at)
        }) {
            *existing = cur.clone();
        } else {
            all.push(cur.clone());
        }
    }
    all.sort_by(|a, b| a.login_at.cmp(&b.login_at).then_with(|| a.id.cmp(&b.id)));

    let now_dt = Local
        .timestamp_opt(now_epoch, 0)
        .single()
        .unwrap_or_else(Local::now);
    let today = now_dt.date_naive();

    // 1. Today
    let (today_start, today_end_midnight) =
        local_day_bounds(today).unwrap_or((now_epoch - 43_200, now_epoch + 43_200));
    let today_end = now_epoch.min(today_end_midnight).max(today_start);
    let (today_secs, today_locked_secs, today_gross_secs, today_first_start, today_segments) =
        day_timeline_and_totals(&all, today_start, today_end);

    // Timeline segments starting at yesterday 20:00 so the 20:00–08:00 night bar
    // preserves pre-midnight activity across midnight cleanly.
    let prev_night_start = (today - Duration::days(1))
        .and_hms_opt(20, 0, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
        .map(|dt| dt.timestamp())
        .unwrap_or(today_start - 4 * 3600);
    let (_, _, _, _, timeline_segments) =
        day_timeline_and_totals(&all, prev_night_start, today_end);

    // 2. Trailing 7 days (0 = today .. 6 = 6 days ago), powering any week_start (Mon..Sun)!
    let today_weekday = today.weekday().num_days_from_monday() as u8;
    let mut trailing_7_days = [(0u64, false); 7];
    let mut trailing_7_timelines: [DayTimeline; 7] = Default::default();
    let hosts_in_window = |lo: i64, hi: i64| -> Vec<String> {
        let mut hosts = BTreeSet::new();
        for rec in &all {
            let re = rec.logout_at.unwrap_or(hi).max(rec.login_at);
            if re > lo && rec.login_at < hi {
                hosts.insert(rec.host.clone());
            }
        }
        hosts.into_iter().collect()
    };
    trailing_7_days[0] = (today_secs, today_gross_secs > 0 || current.is_some());
    trailing_7_timelines[0] = DayTimeline {
        active_secs: today_secs,
        locked_secs: today_locked_secs,
        gross_secs: today_gross_secs,
        first_start: today_first_start,
        segments: today_segments.clone(),
        hosts: hosts_in_window(today_start, today_end),
    };
    for ago in 1..7 {
        let day = today - Duration::days(ago as i64);
        if let Some((ds, de)) = local_day_bounds(day) {
            let (act, lck, grs, first, segs) = day_timeline_and_totals(&all, ds, de);
            trailing_7_days[ago] = (act, grs > 0);
            trailing_7_timelines[ago] = DayTimeline {
                active_secs: act,
                locked_secs: lck,
                gross_secs: grs,
                first_start: first,
                segments: segs,
                hosts: hosts_in_window(ds, de),
            };
        }
    }

    // Default Monday-start fields populated from `trailing_7_days`
    let weekday_idx = today_weekday as usize;
    let mut week_days = [0u64; 7];
    let mut tracked_in_mon_week = 0u64;
    for (i, slot) in week_days.iter_mut().enumerate() {
        if i <= weekday_idx {
            let ago = weekday_idx - i;
            let (secs, tracked) = trailing_7_days[ago];
            *slot = secs;
            if tracked {
                tracked_in_mon_week += 1;
            }
        }
    }
    let week_secs: u64 = week_days.iter().sum();
    let week_avg_secs = week_secs / tracked_in_mon_week.max(1);

    // 3. This month (1st of current calendar month .. now)
    let month_secs = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
        .and_then(|first| local_day_bounds(first).map(|(ms, _)| ms))
        .map(|month_start| active_secs_in_window(&all, month_start, now_epoch))
        .unwrap_or(today_secs);

    // 4. Recent daily breakdowns (last 7 days with activity, newest first)
    let mut recent_days = Vec::new();
    for back in 0..14 {
        let day = today - Duration::days(back);
        let Some((ds, de)) = local_day_bounds(day) else {
            continue;
        };
        let cap = if day == today { now_epoch.min(de) } else { de };
        let (act, lck, grs, _, _) = day_timeline_and_totals(&all, ds, cap);
        if grs == 0 && day != today {
            continue;
        }
        let mut hosts = BTreeSet::new();
        for rec in &all {
            let re = rec.logout_at.unwrap_or(cap).max(rec.login_at);
            if re > ds && rec.login_at < cap {
                hosts.insert(rec.host.clone());
            }
        }
        recent_days.push(DayBreakdown {
            date: day.format("%Y-%m-%d").to_string(),
            active_secs: act,
            locked_secs: lck,
            gross_secs: grs,
            hosts: hosts.into_iter().collect(),
        });
        if recent_days.len() >= 7 {
            break;
        }
    }

    // 5. Recent chronological events (newest day's events + recent up to 40)
    let recent_events = collect_events(&all, now_epoch.saturating_sub(7 * 86_400), now_epoch);

    Snapshot {
        currently_locked: current.is_some_and(SessionRecord::is_locked),
        current_host: current.map(|c| c.host.clone()).unwrap_or_default(),
        current_session: current.map(|c| c.session.clone()).unwrap_or_default(),
        current_source: current.map(|c| c.source).unwrap_or(Source::Heartbeat),
        today_weekday,
        trailing_7_days,
        trailing_7_timelines,
        today_secs,
        today_locked_secs,
        today_gross_secs,
        today_first_start,
        week_secs,
        week_days,
        week_avg_secs,
        month_secs,
        today_segments,
        timeline_segments,
        recent_events,
        recent_days,
        events_log_path,
        admin_month_mins,
    }
}

fn day_timeline_and_totals(
    sessions: &[SessionRecord],
    day_start: i64,
    day_end: i64,
) -> (u64, u64, u64, Option<i64>, Vec<TimelineSegment>) {
    if day_end <= day_start {
        return (0, 0, 0, None, Vec::new());
    }
    let mut active_ivs = Vec::new();
    let mut gross_ivs = Vec::new();
    let mut first_start: Option<i64> = None;

    for rec in sessions {
        let sess_end = rec.logout_at.unwrap_or(day_end).max(rec.login_at);
        let lo = day_start.max(rec.login_at);
        let hi = day_end.min(sess_end);
        if hi <= lo {
            continue;
        }
        first_start = Some(first_start.map_or(lo, |prev| prev.min(lo)));
        gross_ivs.push((lo, hi));
        active_ivs.extend(session_active_intervals(rec, lo, hi));
    }

    let merged_active = merge_intervals(active_ivs);
    let merged_gross = merge_intervals(gross_ivs);

    // Locked intervals on the timeline = grosslogged-in intervals minus active intervals
    // (so if Post B is active while Post A was locked, active wins cleanly!).
    let mut locked_ivs = Vec::new();
    for &(gs, ge) in &merged_gross {
        locked_ivs.extend(subtract_intervals((gs, ge), &merged_active));
    }
    let merged_locked = merge_intervals(locked_ivs);

    let active_secs = merged_len(&merged_active);
    let locked_secs = merged_len(&merged_locked);
    let gross_secs = merged_len(&merged_gross);

    let mut segments = Vec::with_capacity(merged_active.len() + merged_locked.len());
    for (s, e) in merged_active {
        segments.push(TimelineSegment {
            start: s,
            end: e,
            kind: SegmentKind::InUse,
        });
    }
    for (s, e) in merged_locked {
        segments.push(TimelineSegment {
            start: s,
            end: e,
            kind: SegmentKind::Locked,
        });
    }
    segments.sort_by_key(|a| a.start);

    (active_secs, locked_secs, gross_secs, first_start, segments)
}

fn collect_events(sessions: &[SessionRecord], since: i64, now: i64) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    for rec in sessions {
        let sess_end = rec.logout_at.unwrap_or(now).max(rec.login_at);
        if sess_end < since {
            continue;
        }
        if rec.login_at >= since {
            events.push(SessionEvent {
                at: rec.login_at,
                host: rec.host.clone(),
                session: rec.session.clone(),
                kind: EventKind::Login { source: rec.source },
            });
        }
        for &(ls, le_opt) in &rec.locks {
            if ls >= since && ls <= sess_end {
                events.push(SessionEvent {
                    at: ls,
                    host: rec.host.clone(),
                    session: rec.session.clone(),
                    kind: EventKind::Lock,
                });
            }
            if let Some(le) = le_opt {
                if le >= since && le >= ls {
                    events.push(SessionEvent {
                        at: le,
                        host: rec.host.clone(),
                        session: rec.session.clone(),
                        kind: EventKind::Unlock {
                            locked_secs: (le - ls) as u64,
                        },
                    });
                }
            }
        }
        if let (Some(out_at), Some(kind)) = (rec.logout_at, rec.logout_kind) {
            if out_at >= since {
                let (active_secs, locked_secs, _) = session_totals(rec, out_at);
                events.push(SessionEvent {
                    at: out_at,
                    host: rec.host.clone(),
                    session: rec.session.clone(),
                    kind: EventKind::Logout {
                        kind,
                        active_secs,
                        locked_secs,
                    },
                });
            }
        }
    }
    // Newest first so the latest login/lock/logout is immediately at the top.
    events.sort_by_key(|a| std::cmp::Reverse(a.at));
    events.truncate(50);
    events
}
