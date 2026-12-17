# Bugs

Last updated: 2026-12-17 · 2 open bugs (P0: 0, P1: 0, P2: 0, P3: 2)

## Island & notifications

### [P3] A notification that lies about its app can choose which app a click starts
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15; narrowed 2026-12-17)
- **What happens:** Accidental mismatches are fixed (an app named "Files" no longer starts Nautilus; a loose name match must also run the app's program). Still open: a program can name any shown desktop entry in its notification's `desktop-entry` hint, and a click starts that entry, as GNOME does.
- **Expected:** Tie the entry to the sender's process (its executable or its sandbox app id) before starting it.
- **Where:** `src/app/desktop_clock/notify/apps.rs`, `listen.rs` (the sender's pid is known there)

### [P3] Notifications from GNOME-style apps dismissed in GNOME's list stay on the island
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15; narrowed 2026-12-17)
- **What happens:** Notifications closed by their app, dismissed in GNOME's list, or read by switching to their app now leave the island (NotificationClosed and GTK RemoveNotification are followed). What's left: a GNOME-style (GTK `org.gtk.Notifications`) app's notification dismissed in GNOME's own list stays on the island, because GNOME sends no signal for it. It goes once the app takes it back.
- **Expected:** Leave the island when dismissed anywhere. Needs a signal GNOME doesn't give; possibly unfixable without a Shell extension.
- **Where:** `src/app/desktop_clock/notify/listen.rs`

## Log time & Attendo

## Face unlock & unlock methods

## Keyring & logins

## Vault (encrypted files, browsers/Chromium vaults, recovery, trash)

## Notes & tasks

## UI & sidebar

## Other / unclear

## Requests & questions
- **Decided 2026-12-16, not bugs:**
  - Two monitors: no fix planned. Alerts keep popping up on top in their own window while a fullscreen app is open.
  - GNOME Shell's own notifications (Screenshot captured, "X is ready") don't show while the island hides GNOME's banners. Accepted; noted as a known limit in `docs/log-time.md`.
  - Island notifications stay on by default, upgraders from `main` included, with no first-run question. The release's "what's new" showcase introduces them. With the switch off, the notification monitor stops (fixed).
- **Release prep:** a "what's new" showcase (animation) for people updating, introducing island notifications among the rest, and asking people with face unlock to enroll again.
- **Model licence:** the InsightFace face models (det_500m, w600k_r50) are shared for non-commercial use and are mirrored by Sauron's release storage; `docs/unlock-methods.md` now credits InsightFace; the README credits still don't. Confirm redistribution is fine.
- **Missing tests:**
  - the notification listening loop itself (the bus monitor, end to end);
  - Attendo `run_helper`: timeout and kill, output over 4 KiB, a process holding the pipe open;
  - the Disconnect-sheet erase path;
  - the WebKit navigation policy (needs a display).
