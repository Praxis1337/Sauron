# Log Time (Active Session Tracking & School Calibration)

> Back to [Documentation Index](README.md)

Log Time tracks how long you are actively logged into campus workstations while cutting out intervals when your screen is locked, displaying **Today**, **This week** (with daily average and `Mon`–`Sun` bars), **This month**, and a segmented **Today** timeline (`In use` vs striped `Locked`), while keeping a clean on-disk `events.log` at `~/.local/share/beaucold/logtime/events.log` for calibration with school Intra numbers.

---

## 1. Signal Sources (Campus `42-lock` + Linux Fallbacks)

[`src/logtime/seat.rs`](../src/logtime/seat.rs) probes the active session using a layered priority order:

1. **Session start (`login_at`)**:
   - Queries `loginctl show-session <id> -p TimestampMonotonic` for the active local graphical session matching `getuid()` (`Remote=no`) and converts boot-monotonic microseconds to Unix epoch seconds via `clock_gettime(CLOCK_MONOTONIC)` — capturing the **exact login second** even if BeauCold started mid-session, with zero locale/date-parsing fragility.
   - Falls back to `/var/log/wtmp` (`USER_PROCESS` on `:0`) or BeauCold's startup timestamp.
2. **Screen lock intervals (`locks`)**:
   - **Tier 1 — Campus `42-lock` (`/run/42-lock/seat0.json`)**: Watched via `inotify` (`IN_CLOSE_WRITE | IN_MOVED_TO`) in [`src/logtime/watcher.rs`](../src/logtime/watcher.rs) plus a 2-second poll. Reads `"locked"` and the exact `"intervals": [[start, end], ...]` recorded by the campus lock supervisor so BeauCold's lock/unlock cuts match the post's supervisor to the second.
   - **Tier 2 — Standard Linux (`LogindDbus`)**: Falls back automatically to `systemd-logind` (`LockedHint`) and `org.gnome.ScreenSaver.GetActive` over D-Bus on non-campus Linux desktops.
   - **Tier 3 — Independent Heartbeat ("Plan B")**: Tracks active intervals purely from periodic heartbeats while BeauCold is running if neither `42-lock` nor `logind` is present.

---

## 2. Multi-Machine Hybrid ("Mix") Logout Recovery

On 42/1337 clusters, `$HOME` is an iSCSI XFS disk mounted on one workstation at a time. When switching from **Post A** to **Post B**, [`src/logtime/store.rs`](../src/logtime/store.rs) and [`src/logtime/watcher.rs`](../src/logtime/watcher.rs) combine four mechanisms so active time is neither lost nor double-counted:

| Logout Path | `LogoutKind` | How `logout_at` is recorded |
| --- | --- | --- |
| **Normal logout / Quit / 37m ESC / 42m auto-delog** | `graceful` | Caught via `SIGTERM` / `SIGHUP` or `Msg::Quit` *before* `iscsi_umount` detaches `$HOME`, flushed atomically with `fsync`. |
| **Crash or reboot on the *same* post** | `wtmp` | Reconciled on next startup on that post from local `/var/log/wtmp` (`DEAD_PROCESS` on matching `tty` or `BOOT_TIME`). |
| **Walked away locked on Post A → Force-login on Post B** | `switch_while_locked` | Instant `fsync` on `LOCK` already recorded `[lock_start, None]` in `$HOME`; Post B closes Post A at `min(now, lock_start + 42m)`. Active time stopped at `lock_start` (exact to the second). |
| **Power loss / Force-login on Post B while Post A was unlocked** | `switch_while_active` | Closed at Post A's last 20-second `fsync`'d `last_seen_at` checkpoint (bounded by `now`, within ≤ 20s). |

> **Plan B Fallback Note:** If campus supervisor files ever change or cause discrepancies during testing, BeauCold can also run in pure **Plan B (always-on 1-minute heartbeat mode)** using the exact same `open/<host>-<session>.tsv` checkpoint and interval union engine, completely independent of school scripts.

---

## 3. Interval Math & School Calibration (`src/logtime/calc.rs`)

All storage in `~/.local/share/beaucold/logtime/` (`0700`, symlink-safe) preserves **raw session and lock intervals** (`sessions/YYYY-MM.tsv` + `open/<host>-<session>.tsv` + human-readable `events.log`):

- **Midnight splitting**: Overnight sessions split cleanly across local `00:00:00` boundaries.
- **Overlap union**: Active intervals from multiple posts are merged (`union`) so overlapping seconds during a post switch are never double-counted.
- **Configurable week start & untracked past days**: Because weekly logtime windows vary per student (`Sun`–`Sat`, `Mon`–`Sun`, etc.), `Config::week_start` (`settings.ini` `week_start=mon..sun`) lets the user pick any weekday as the start of their week right from the `THIS WEEK` card. Past days in the current week where BeauCold had no recorded session (because the app wasn't active yet) are highlighted in a distinct amber outline (`DayStatus::Untracked`) rather than looking like future days, and are excluded from the daily average denominator.
- **School Intra calibration**:
  - `~/.local/share/beaucold/logtime/events.log` records every `LOGIN`, `LOCK`, `UNLOCK`, and `LOGOUT` on disk with ISO-8601 local timestamps, workstation hostname (`c2r9p5`), `LogoutKind`, and `active` / `locked` / `gross` durations, keeping the UI clean while preserving full auditability.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/logtime/mod.rs`](../src/logtime/mod.rs) | Public types (`SessionRecord`, `Snapshot`, `WeekView`, `DayStatus`, `TimelineSegment`, `SessionEvent`, `Source`, `LogoutKind`) and duration formatters |
| [`src/logtime/seat.rs`](../src/logtime/seat.rs) | `/run/42-lock/seat0.json` parser, `loginctl` monotonic start-time probe, GNOME ScreenSaver D-Bus check, `/var/log/wtmp` reader |
| [`src/logtime/store.rs`](../src/logtime/store.rs) | `fsync`-hardened `open/` checkpoints, monthly `sessions/YYYY-MM.tsv` archive, stale-session reconciliation, `events.log`, `calibration.tsv` |
| [`src/logtime/calc.rs`](../src/logtime/calc.rs) | Interval subtraction, multi-post overlap union, local midnight splitting, trailing-7-day history, Today/Week/Month/Timeline calculation |
| [`src/logtime/watcher.rs`](../src/logtime/watcher.rs) | Background `inotify` + poll thread, 20s `fsync` heartbeats, `SIGTERM`/`SIGHUP` & `ShutdownHandle` hooks |
| [`src/logtime/tests.rs`](../src/logtime/tests.rs) | Unit tests for `seat0.json`, lock subtraction, midnight splits, overlap union, post switches, `wtmp` recovery, custom week starts, and symlink hardening |
| [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) | `logtime_watch` Iced subscription |
| [`src/app/update/logtime.rs`](../src/app/update/logtime.rs) | `LogTimeState` and `Msg::LogTime*` handlers (`LogTimeUpdated`, `LogTimeSetWeekStart`) |
| [`src/app/view/logtime/mod.rs`](../src/app/view/logtime/mod.rs) | Log Time tab UI (3 summary cards, `THIS WEEK` chart with week-start selector & untracked-day indicator, `CleanCanvas` striped `TODAY` timeline) |
| [`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs) | Live Today / This week quick card & mini weekly sparkline on the Home tab |
