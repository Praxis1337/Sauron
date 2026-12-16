# Log Time (Active Session Tracking & School Calibration)

> Back to [Documentation Index](README.md)

**Today** and **This week** show active time on your workstations, excluding locked periods. Select the progress ring or **Your week** to change the weekly goal or first day of the week. The summary stays on the current week while you browse.

Use the arrows in **Week** to see the previous week (while following Attendo, the period before this one). **Month** shows the current month and its active days. Select **Today**, a bar or a calendar date to open its timeline. Switch between **Session** and **Full day** to see active time and striped lock intervals. Press Escape or the close button to return.

The **Attendo** row flags yesterday if the portal explicitly marked it uncounted. Open the row to connect, refresh, or review sponsored days and meals. Connecting automatically imports dated hours into Log time.

**Attendo periods**. While **Follow Attendo's week** is on (**Settings → Log time → Week**), Log time follows Attendo's period. A period ends after 7 counted days; a day counts when Attendo marks it counted. Days you didn't attend have no row. Every day's hours count toward the period total and goal, counted or not. Log time shows the 7 counted days as bars, and today is the day after the ones counted so far (day counted + 1). The hours of days not counted are added to the total and shown as a line under the bars.

Otherwise, or without an Attendo report, **This week** uses **Week starts on**, and today stays on its weekday. For completed days, a day Attendo counted shows Attendo’s hours. Any other day shows the higher of Attendo’s hours and local tracking, so Attendo never lowers your own time. For today, Sauron uses Attendo only when its confirmed reading plus local activity since that reading is higher than local time. Attendo’s estimate is never used. Local session and lock timelines are unchanged. The island uses the same week and totals. Home keeps its own view of the week.

Each completed day Attendo reports is saved in `~/.local/share/sauron/attendo-days.tsv` (private, up to 400 days). These days stay after they leave the portal’s 14-day history.

The session log is stored at `~/.local/share/sauron/logtime/events.log`.

---

## The island

On composited X11 desktops, the island sits in the top bar by default. Existing visibility and placement settings are preserved. Use **Settings → Island → Show the island** to bring it back. Closing Sauron's main window leaves the timer running. Turning off the island leaves local tracking enabled.

- On the top bar the island covers GNOME's own clock. It shows one thing at a time, and only what's happening. It has up to three parts, always in this order, each lit under the pointer and each growing into its own card:
  - **Day**: the date and time as GNOME shows them, then today's timer with its gauge. Click it for the Today card, laid out like GNOME's own: the notifications on the left; on the right the month, each day's logged time against its share of the weekly goal, then the picked day (today live) and this week.
  - **Now**, only while something happens, and one thing: a Monitor alert waiting for an answer (the pill turns red), an eye break about to start, a file arriving or leaving with Share, the Focus timer's ring and countdown (grey while paused), or else the bars of what's playing. Click it for the timer's card (Pause or Resume, +5 min on a countdown, Stop), or the player. With a timer and music both on, the card has **Focus** and **Media** tabs.
  - **Status**, only with something to say, as one dot: green while an app uses the camera, orange while a program shares the screen, the moon in Do not disturb, lit while notifications are unseen and faint once they're all seen. Click it for the Today card.

  Move the pointer away, or click elsewhere, and the card folds back.
- Sauron's other tools ask from the island while it can be seen, and it stays until answered: a **Monitor alert** (**OK**, **Show activity**, **Dismiss all** when more wait; one at a time), the note 30 seconds before an **eye break** (**Start now**, **Snooze 10 min**; the break itself keeps its window) and a **Share offer** (**Accept**, **Decline**). Notification banners wait meanwhile. When the island can't be seen (a full-screen app, the island off) each tool uses its own window, as before. **Settings → Island → Also in the island** has a switch for each: Focus timer, Eye breaks, Camera and screen in use, Monitor alerts, Share requests.
- Notifications from every app appear as banners out of the island, and wait in its list. This includes GNOME-style apps (Settings, Software, Files…) and sandboxed apps, which send theirs through GNOME's own notification service. A notification that comes with a picture, such as the sender's face in a Discord message, shows it, with the app's letter in its corner. The list, on the Today card, is one list, newest first, each notification with its app and how long ago. It shows the newest four; **Show more** unfolds the rest, and the list scrolls. While an app uses the camera or the screen, a line on top of the list says who and since when (**Review** opens Monitor). Clicking a notification opens what it's about. A GNOME-style app's notification runs its action, the same as in GNOME's list (the conversation, the update, the file). Other apps' windows are brought up instead, and an app that's closed is started. A notification with nothing to open (one sent from a terminal) is just marked read. Each notification has an **×**, or you can swipe it right to dismiss it. **⌄** shows a long message in full. A banner is one line: who, what they said, and how many more wait. Under the pointer it opens to the whole message with **Open** and **Dismiss**. **Do not disturb** only holds the banners back. Notifications still arrive in the list, whole. The switch in the list and **Settings → Island → Do not disturb** are the same switch, and GNOME's own follows them. Turn off **Show notifications in the island** to leave notifications to GNOME. Sauron switches GNOME's own banners off while it shows them, and back on when it stops.
- Off the top bar, drag the island to move it. **Settings → Island** has the top bar, placement, the timer and notifications. **Settings → General → Reduce motion** keeps the island (and the rest of Sauron) from springing and sliding. **Settings → Log time** has the weekly goal and idle reminders. The top bar is an overlay on the primary display. If there is no suitable reserved panel area, the island floats instead. The default goal is **30 active hours per week**. Progress resets on the day you choose under **Log time → Your week → Week starts on**. Earlier daily goal settings are ignored.
- **Test alert** draws a six-second border. Automatic reminders use X11's time since the last input. The outline appears during the final 15 seconds of the interval you choose, then clears on input or expiry. It lets clicks through and never locks the computer or affects time accounting.

The [island worker](../src/app/desktop_clock/) uses live Log time snapshots. Between updates it projects the active seconds for display only. It hides during screen lock, a full-screen application, or an Eyes Comfort break, and waits for a fresh sample after midnight or a stale session. All history stays with the existing watcher. On unsupported desktops, Log time remains available in the main window.

### Connect 1337 Attendo

Open the **Attendo** row in Log time, choose **Connect Attendo** and sign in with your 42 account on the official portal. The sign-in window closes after Sauron receives a valid report. If you have finished signing in and the window stays open, click **Return to Attendo and check my session**. This button appears after 12 seconds or when the page fails to load. You can also connect from **Settings → Log time → 1337 Attendo**. WebKit keeps a separate session for Sauron. The local clock works independently.

**Offline access**. Sauron keeps the latest successful summary in a private file of up to 4 KiB. It includes dated hours for the current month and the last 14 completed days, with meal details limited to those 14 days. The clock shows when it was saved and refreshes it after startup. If the portal is unreachable, you can still open **Attendo history**. An expired sign-in keeps the saved report (“Session expired · Showing saved hours”) until you sign in again; only **Disconnect** removes the saved session.

**Yesterday and meal history**. Open the **Attendo** row for **Attendo history**: **Last 7 days** shows the last seven completed days, **7 days before** the seven before them. Select a date to inspect its hours, counted status, sponsorship, and any reported meal names. Attendo’s seven counted days may span more than a calendar week. A missing meal record is unknown. Sauron shows “No meal” only for an explicit negative record. Today’s meals stay pending even if hours are available.

**Counting a day**. When the profile explicitly marks an uncounted day as eligible, **Count in Attendo** opens the official profile. Otherwise **View profile** lets you check directly. Choose the date and confirm on Attendo. Choose **Refresh and close** to fetch the result. Sauron never marks a day counted on its own.

- Use **Refresh** for an immediate update. While linked, Sauron checks again on startup and every ten minutes when unlocked. If the session expires, sign in again. Failed refreshes display a status alongside the last successful reading when available.
- WebKit manages sign-in data under `~/.local/share/sauron/attendo-webkit/` in a dedicated private directory. Sauron does not import browser profiles or require a pasted token. **Disconnect** clears the local WebKit profile, stops refreshes and removes the saved summary. Sauron asks first whether to keep the hours it imported. It does not sign out other browsers.
- The sign-in window uses system Python 3, PyGObject, GTK 3 and WebKit2GTK 4.0 or 4.1. After sign-in, review or sync, Sauron checks the files in `attendo-webkit/cache/` and clears that cache if they exceed 2 MiB. The threshold excludes persistent sign-in data. The cache can temporarily exceed it during a visit or if cleanup fails.
- The [profile reader](../src/app/attendo/profile.py) depends on the portal's page format. Run `python3 -I tests/attendo_profile.py` to check offline fixtures without a login.

## 1. Signal Sources (Campus `42-lock` + Linux Fallbacks)

[`src/logtime/seat.rs`](../src/logtime/seat.rs) probes the active session using a layered priority order:

1. **Session start (`login_at`)**:
   - Queries `loginctl show-session <id> -p TimestampMonotonic` for the active local graphical session matching `getuid()` (`Remote=no`) and converts boot-monotonic microseconds to Unix epoch seconds via `clock_gettime(CLOCK_MONOTONIC)` — capturing the **exact login second** even if Sauron started mid-session, with zero locale/date-parsing fragility.
   - Falls back to `/var/log/wtmp` (`USER_PROCESS` on `:0`) or Sauron's startup timestamp.
2. **Screen lock intervals (`locks`)**:
   - **Tier 1 — Campus `42-lock` (`/run/42-lock/seat0.json`)**: Watched via `inotify` (`IN_CLOSE_WRITE | IN_MOVED_TO`) in [`src/logtime/watcher.rs`](../src/logtime/watcher.rs) plus a 2-second poll. Reads `"locked"` and the exact `"intervals": [[start, end], ...]` recorded by the campus lock supervisor so Sauron's lock/unlock cuts match the post's supervisor to the second.
   - **Tier 2 — Standard Linux (`LogindDbus`)**: Falls back automatically to `systemd-logind` (`LockedHint`) and `org.gnome.ScreenSaver.GetActive` over D-Bus on non-campus Linux desktops.
   - **Tier 3 — Independent Heartbeat ("Plan B")**: Tracks active intervals purely from periodic heartbeats while Sauron is running if neither `42-lock` nor `logind` is present.

---

## 2. Multi-Machine Hybrid ("Mix") Logout Recovery

On 42/1337 clusters, `$HOME` is an iSCSI XFS disk mounted on one workstation at a time. When switching from **Post A** to **Post B**, [`src/logtime/store.rs`](../src/logtime/store.rs) and [`src/logtime/watcher.rs`](../src/logtime/watcher.rs) combine four mechanisms so active time is neither lost nor double-counted:

| Logout Path | `LogoutKind` | How `logout_at` is recorded |
| --- | --- | --- |
| **Normal logout / Quit / 37m ESC / 42m auto-delog** | `graceful` | Caught via `SIGTERM` / `SIGHUP` or `Msg::Quit` *before* `iscsi_umount` detaches `$HOME`, flushed atomically with `fsync`. |
| **Crash or reboot on the *same* post** | `wtmp` | Reconciled on next startup on that post from local `/var/log/wtmp` (`DEAD_PROCESS` on matching `tty` or `BOOT_TIME`). |
| **Walked away locked on Post A → Force-login on Post B** | `switch_while_locked` | Instant `fsync` on `LOCK` already recorded `[lock_start, None]` in `$HOME`; Post B closes Post A at `min(now, lock_start + 42m)`. Active time stopped at `lock_start` (exact to the second). |
| **Power loss / Force-login on Post B while Post A was unlocked** | `switch_while_active` | Closed at Post A's last 20-second `fsync`'d `last_seen_at` checkpoint (bounded by `now`, within ≤ 20s). |

> **Plan B Fallback Note:** If campus supervisor files ever change or cause discrepancies during testing, Sauron can also run in pure **Plan B (always-on 1-minute heartbeat mode)** using the exact same `open/<host>-<session>.tsv` checkpoint and interval union engine, completely independent of school scripts.

---

## 3. Interval Math & School Calibration (`src/logtime/calc.rs`)

All storage in `~/.local/share/sauron/logtime/` (`0700`, symlink-safe) preserves **raw session and lock intervals** (`sessions/YYYY-MM.tsv` + `open/<host>-<session>.tsv` + human-readable `events.log`):

- **Midnight splitting**: Overnight sessions split cleanly across local `00:00:00` boundaries.
- **Overlap union**: Active intervals from multiple posts are merged (`union`) so overlapping seconds during a post switch are never double-counted.
- **Configurable week start & untracked past days**: Because weekly logtime windows vary per student (`Sun`–`Sat`, `Mon`–`Sun`, etc.), `Config::week_start` (`settings.ini` `week_start=mon..sun`) lets the user pick any weekday as the start of their week right from the `THIS WEEK` card. Past days in the current week where Sauron had no recorded session (because the app wasn't active yet) are highlighted in a distinct amber outline (`DayStatus::Untracked`) rather than looking like future days, and are excluded from the daily average denominator.
- **School Intra calibration**:
  - `~/.local/share/sauron/logtime/events.log` records every `LOGIN`, `LOCK`, `UNLOCK`, and `LOGOUT` on disk with ISO-8601 local timestamps, workstation hostname (`c2r9p5`), `LogoutKind`, and `active` / `locked` / `gross` durations, keeping the UI clean while preserving full auditability.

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
| [`src/app/view/logtime/mod.rs`](../src/app/view/logtime/mod.rs) | Log time summary, week and month charts, session timeline, clock settings and Attendo history |
| [`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs) | Live Today / This week quick card & mini weekly sparkline on the Home tab |
