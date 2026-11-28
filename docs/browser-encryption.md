# Browser Encryption

> Back to [Documentation Index](README.md) · See also [Encrypted Vault](encrypted-vault.md)

BeauCold includes a guided workflow to protect Linux browser profiles (passwords, cookies, history, sessions, and extensions) using the same `gocryptfs` vault, while making protected browsers feel native: clicking a browser in your app menu prompts to unlock, and closing the browser automatically locks its profile again.

---

## 1. Supported Browsers & Cache Handling

The static browser registry `BROWSERS` in [`src/browsers/mod.rs`](../src/browsers/mod.rs) defines each browser's ID, display name, profile directory, cache directories, and `.desktop` launcher filenames:

- **Gecko-based**: Firefox, Zen, LibreWolf, Floorp, Waterfox
- **Chromium-based**: Google Chrome, Chromium, Brave, Microsoft Edge, Opera, Vivaldi

To keep encrypted profiles small and fast:
- **Profile caches** (`profile_caches`, e.g. `cache2`, `startupCache`, `Code Cache`, `GPUCache`) are excluded during encryption and cleared when locking.
- **External caches** (`caches`, e.g. `~/.cache/mozilla/firefox`) are cleared alongside locking so sensitive cached pages are not left unencrypted outside the profile.

---

## 2. Seamless App-Menu Launching (`.desktop` Wrapping)

When a browser is protected, [`src/browsers/launchers.rs`](../src/browsers/launchers.rs) synchronizes user `.desktop` entries in `~/.local/share/applications`:

- **System-installed browsers**: Creates a user override `.desktop` entry tagged with `X-BeauCold-Launcher=true` whose `Exec=` invokes `beaucold --browser <id> %U`.
- **User-installed browsers** (already in `~/.local/share/applications`): Wraps the existing `.desktop` file in place, storing the original `Exec=` and `DBusActivatable=` values in `X-BeauCold-Original-*` headers so unprotecting restores the file byte-for-byte.
- **Launch flow** ([`src/main.rs`](../src/main.rs) → `open_browser`):
  1. If the browser's encrypted folder(s) are already unlocked, launches the browser immediately.
  2. If locked and BeauCold is running, forwards the request over the single-instance socket (`Msg::OpenBrowser`) so BeauCold prompts to unlock and then starts the browser.
  3. If BeauCold is not running, starts BeauCold with `BEAUCOLD_OPEN_BROWSER` set so it unlocks and opens the browser right away.

---

## 3. Auto-Lock on Browser Close

- While a protected browser's profile is unlocked, [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) runs `browser_watch` for that profile directory.
- `browser_watch` checks `beaucold::browsers::users_of("/proc", &profile)` every 2 seconds.
- When the browser transitions from running → no open file descriptors in its profile, `Msg::BrowserClosed` fires ([`src/app/update/browsers.rs`](../src/app/update/browsers.rs)) and automatically locks that browser's folder via `vault::lock_folder`.

---

## 4. Guided Browser Protection Setup

The multi-step wizard (`Guide` enum in [`src/app/types.rs`](../src/app/types.rs)) walks the user through:
1. **Vault** — How encrypted folders work.
2. **Browsers** — What a browser profile stores and how protected launching works.
3. **Choose** — Pick installed browsers (with background profile size measurement) and optional extra folders.
4. **Check** — Disk space plan, backup location, and live detection of running browsers (with a one-click **Close browsers** action via `browsers::close`).
5. **Password** — Enter/confirm the vault password.
6. **Working → Done** — Encrypts the selected profiles, syncs `.desktop` launchers, and shows any backup notes.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/browsers/mod.rs`](../src/browsers/mod.rs) | `Browser` struct, `BROWSERS` registry, profile/cache sizing & clearing, `users_of`, `close` |
| [`src/browsers/launchers.rs`](../src/browsers/launchers.rs) | `.desktop` entry parsing, wrapping, unwrapping, `sync_launchers`, `Browser::launch` |
| [`src/browsers/tests.rs`](../src/browsers/tests.rs) | Browser profile, cache, launcher wrapping, and `/proc` user detection tests |
| [`src/main.rs`](../src/main.rs) | `--browser <id>` launcher entry point (`open_browser`) |
| [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) | `browser_watch` subscription for auto-locking on browser close |
| [`src/app/update/browsers.rs`](../src/app/update/browsers.rs) | Guided setup state machine, `OpenBrowser`, `BrowserClosed`, `BrowserLocked` handlers |
| [`src/app/view/browser_setup.rs`](../src/app/view/browser_setup.rs) | Guided browser protection wizard UI |
| [`src/app/appicon.rs`](../src/app/appicon.rs) | Resolves desktop icon paths for installed browsers |
