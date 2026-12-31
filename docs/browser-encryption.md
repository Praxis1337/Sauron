# Browser Encryption

> Back to [Documentation Index](README.md) · See also [Encrypted Vault](encrypted-vault.md)

Sauron includes a guided workflow to protect Linux browser profiles (passwords, cookies, history, sessions, and extensions) using the same `gocryptfs` vault, while making protected browsers feel native: clicking a browser in your app menu prompts to unlock, and closing the browser automatically locks its profile again.

---

## 1. Supported Browsers & Cache Handling

The static browser registry `BROWSERS` in [`src/browsers/mod.rs`](../src/browsers/mod.rs) defines each browser's ID, display name, profile directory, cache directories, and `.desktop` launcher filenames. Firefox's profile directory is found when it's needed (`Browser::profile_dir`): the one Sauron already encrypted, else `~/.mozilla` when it holds `firefox/profiles.ini` (accounts from before Firefox moved keep using it), else `~/.config/mozilla`:

- **Gecko-based**: Firefox, Zen, LibreWolf, Floorp, Waterfox
- **Chromium-based**: Google Chrome, Chromium, Brave, Microsoft Edge, Opera, Vivaldi

To keep encrypted profiles small and fast:
- **Profile caches** (`profile_caches`, e.g. `cache2`, `startupCache`, `Code Cache`, `GPUCache`) are excluded during encryption and cleared when locking.
- **External caches** (`caches`, e.g. `~/.cache/mozilla/firefox`) are cleared alongside locking so sensitive cached pages are not left unencrypted outside the profile.
- **Moved caches** (Chromium-based only): while the profile is open, its busiest caches (`Code Cache`, `GPUCache`, the shader caches…) live in a private folder outside it, `~/.cache/<browser>/sauron/`, linked from inside the profile (`Browser::link_caches`); written through gocryptfs they would make the browser several times slower. Locking takes the links away and deletes that folder. So does the end of the desktop session ([`src/vault/logout.rs`](../src/vault/logout.rs)): once the browser has closed, its links and the caches outside go before its folder is unmounted, and if it hasn't closed in time, the caches outside go all the same. The caches inside the encrypted profile are left for the next lock then (deleting them through gocryptfs could take longer than the session has left). A link to a `sauron/` folder that isn't there (made on another computer whose `~/.cache` was on a disk of its own) is removed at unlock and at lock, so the browser keeps that cache inside instead.

---

## 2. Seamless App-Menu Launching (`.desktop` Wrapping)

When a browser is protected, [`src/browsers/launchers.rs`](../src/browsers/launchers.rs) synchronizes user `.desktop` entries in `~/.local/share/applications`:

- **System-installed browsers**: Creates a user override `.desktop` entry tagged with `X-Sauron-Launcher=true` whose `Exec=` invokes `sauron --browser <id> %U`.
- **User-installed browsers** (already in `~/.local/share/applications`): Wraps the existing `.desktop` file in place, storing the original `Exec=` and `DBusActivatable=` values in `X-Sauron-Original-*` headers so unprotecting restores the file byte-for-byte. Other entries that start the same program (web apps, "open with") are wrapped too; programs are compared by where they really are, since Chrome's web apps name the file its menu entry's link leads to.
- **Launch flow** ([`src/main.rs`](../src/main.rs) → `open_browser`):
  1. If the browser's encrypted folder(s) are already unlocked, launches the browser immediately, unless a vault operation is running (`vault::at_work`): the running Sauron then opens it once that's done, or, with no Sauron running, the launcher waits for it.
  2. If locked and Sauron is running, forwards the request over the single-instance socket (`Msg::OpenBrowser`) so Sauron prompts to unlock **that browser only** ("Unlock <Browser>") and then starts it. Your other folders and browsers stay locked.
  3. If Sauron is not running, starts Sauron with `SAURON_OPEN_BROWSER` set so it unlocks and opens the browser right away.
  - A browser asked for while Sauron is busy waits: the message at the bottom of the page says so ("… opens once its data is locked"), and as soon as Sauron is free and no popup is on screen, it's opened, or its unlock is asked for (`App::open_waiting_browser`).
- **Chromium's lock** (`SingletonLock`, a link to `<computer>-<pid>`): one left on this computer by a browser that's gone is removed at launch and when the browser list refreshes, unless a program here has the profile open. The link is read again right before each removal (the lock itself last), so a browser starting meanwhile keeps the lock it just took. On the 1337 clusters (both computers' full names end in `.1337.ma`), a lock naming another computer is removed the same way, without asking: nobody can be logged in on two of them at once, so it was left by a browser killed at logout. A lock naming any other computer is never removed on its own: Sauron asks whether to open the browser here anyway (it may still be open there). That question waits until the popup on screen, if any, closes, like Sauron's other prompts; when it's finally shown, the lock is read again, and the question is dropped if the lock no longer names another computer. A second click on the browser while the question is on screen asks it once, not twice.

---

## 3. Auto-Lock on Browser Close

- While a protected browser's profile is unlocked, [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) runs `browser_watch` for that profile directory.
- `browser_watch` checks `sauron::browsers::users_of("/proc", &profile)` every 2 seconds, on one long-lived thread shared by all watched profiles (no new thread per check).
- When the browser transitions from running → no open file descriptors in its profile, `Msg::BrowserClosed` fires ([`src/app/update/browsers.rs`](../src/app/update/browsers.rs)) and automatically locks that browser's folder via `vault::lock_folder`. Sauron is busy while it locks, so reopening the browser at that moment waits for the lock (and its cache cleanup) to finish instead of racing it, then asks to unlock it. If it did open again just as the lock began, it simply stays unlocked until it next closes.

---

## 4. Guided Browser Protection Setup

The setup (`Guide` enum in [`src/app/types.rs`](../src/app/types.rs)) shows one thing at a time:
1. **Intro** — What protecting does, and what to know first.
2. **Choose** — Pick installed browsers (with background profile size measurement) and folders, from the file chooser or by typing a path.
3. **Check** — Whether there's room and what becomes of the originals. A browser that's running comes first: **Close Firefox** closes it (`browsers::close`). With no room for a backup, it goes on only once DELETE is typed.
4. **Password** — Enter the vault password, or choose one the first time.
5. **Working → Done** — Encrypts the selected profiles, syncs `.desktop` launchers, and says where the backup is. If the phone has to be paired again, **Pair phone** is there.

When folders are already encrypted, the guide adds the new profiles beside them (`vault::add_folders`): only the new ones are encrypted and opened, and items already open (a running browser included) or locked stay as they are. Locked items don't stop the guide; only an old-style vault does. Phone and face unlock follow the new folder set as described in [Unlock Methods](unlock-methods.md).

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/browsers/mod.rs`](../src/browsers/mod.rs) | `Browser` struct, `BROWSERS` registry, profile/cache sizing & clearing, moved caches, Chromium's lock, `users_of`, `close` |
| [`src/vault/logout.rs`](../src/vault/logout.rs) | Flushing and closing the open folders when the session ends, and clearing a browser's caches outside them |
| [`src/browsers/launchers.rs`](../src/browsers/launchers.rs) | `.desktop` entry parsing, wrapping, unwrapping, `sync_launchers`, `Browser::launch` |
| [`src/browsers/tests.rs`](../src/browsers/tests.rs) | Browser profile, cache, launcher wrapping, and `/proc` user detection tests |
| [`src/main.rs`](../src/main.rs) | `--browser <id>` launcher entry point (`open_browser`) |
| [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) | `browser_watch` subscription for auto-locking on browser close |
| [`src/app/update/browsers.rs`](../src/app/update/browsers.rs) | Guided setup state machine, `OpenBrowser`, `BrowserClosed`, `BrowserLocked` handlers |
| [`src/app/view/ask/guide.rs`](../src/app/view/ask/guide.rs) | The setup's pages |
| [`src/app/appicon.rs`](../src/app/appicon.rs) | Resolves desktop icon paths for installed browsers |
