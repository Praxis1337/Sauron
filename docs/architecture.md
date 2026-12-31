# Architecture & UI

> Back to [Documentation Index](README.md)

Sauron is structured as a **library crate (`sauron`)** containing all core security, monitoring, encryption, and storage logic, paired with a **binary crate (`src/main.rs`)** that drives the desktop GUI (built with `iced 0.14`), always-on-top alert popups, and browser launcher shim.

---

## 1. Entry Points & Process Modes

At startup, [`src/main.rs`](../src/main.rs) disables core dumps and `ptrace` attachment via `prctl(PR_SET_DUMPABLE, 0)` so folder passwords in memory cannot be read by other processes of the same user. It then dispatches into one of these modes:

1. **Protected browser launcher (`sauron --browser <id> [args...]`)** — Checks if the browser's encrypted profile is already unlocked; if so, launches the browser directly. If locked, asks the running Sauron instance to unlock and open it (or starts Sauron if not running).
2. **Alert popup helper (`sauron --alert <mode> [kind]`)** — Runs a lightweight, always-on-top alert window ([`src/popup.rs`](../src/popup.rs)) spawned by the main GUI so alerts appear above full-screen or unfocused windows.
3. **Eye break (`sauron --eye-break dark|light [warn]`)** — Runs the 20-second break, or the note 30 seconds before it ([`src/eye_popup.rs`](../src/eye_popup.rs), see [Eyes Comfort](eyes-comfort.md)).
4. **Update card (`sauron --update-card dark|light`)** — Offers a new release in a window of its own, and stays up while the update restarts Sauron ([`src/update_card/`](../src/update_card/), see [Updates & Releases](updates-and-releases.md)).
5. **Command output** — Prints the version (`-V` / `--version`) or usage information (`-h` / `--help`) via [`src/cli.rs`](../src/cli.rs).
6. **Main GUI (`run_gui`)** — Claims the single-instance lock ([`src/instance.rs`](../src/instance.rs)). If another copy is running, `--settings` opens its Settings page. Started from a terminal, it then forks into the background (`detach`: `setsid`, output to `/dev/null`) and gives the terminal back at once, so closing the terminal doesn't stop Sauron; `--foreground` keeps it attached. At login it starts with its window hidden. It then resolves and migrates paths ([`src/config/paths.rs`](../src/config/paths.rs)), registers the desktop icon ([`src/desktop.rs`](../src/desktop.rs)), loads configuration ([`src/config/mod.rs`](../src/config/mod.rs)), and launches the transparent, borderless Iced window.

The windows of modes 2 to 4 are all made with [`src/glass_card/`](../src/glass_card/): a card on live frosted glass that springs open, changes and folds away as the island does. They are override-redirect windows above everything that never take the keyboard, so what's being typed can't press their buttons. Under Wayland the glass is solid, and with GNOME's animations off they appear and change without moving. An alert, a break and its note can be dragged out of the way.

---

## 2. Iced MVU Application (`src/app/`)

The GUI follows Iced's **Model–View–Update (MVU)** pattern, split into focused modules:

- **Model & Bootstrap** — [`src/app/mod.rs`](../src/app/mod.rs) defines `App` state, `App::new`, `App::title`, `App::theme`, and `App::view`, plus `off_runtime` helpers that run blocking work on dedicated OS threads so quitting never stalls on Tokio's blocking pool.
- **Types & Messages** — [`src/app/types.rs`](../src/app/types.rs) holds `Msg`, `Switch`, `Modal`, wizard state enums (`Setup`, `Guide`, `PhoneStep`), `BrowserInfo`, `VaultPick`, `UnlockHow`, `PhoneRun`, `AreaStats`, and `FeedItem`.
- **App plumbing** — [`helpers.rs`](../src/app/helpers.rs) (settings save, audit log, opening sheets, theme), [`alerts.rs`](../src/app/alerts.rs) (activity feed and raising alerts), [`pass_grace.rs`](../src/app/pass_grace.rs) (the 3-minute password window), [`vault_state.rs`](../src/app/vault_state.rs), [`browser_guide.rs`](../src/app/browser_guide.rs), [`face_phone.rs`](../src/app/face_phone.rs), [`system.rs`](../src/app/system.rs) (GNOME's theme and motion settings, followed on a thread of their own with `gsettings monitor`, so they change while the window is hidden and the window never waits on them; showing and hiding the window: while it's hidden, the view is a sleeping [`Dormant`](../src/app/view/dormant.rs) widget that lays out and draws nothing and keeps the page's widget state for when it shows again; it goes to sleep only once the window is really gone, so GNOME's close animation plays on the page) and [`motion.rs`](../src/app/motion.rs) (asks for frames only while something moves; still when GNOME's animations are off, see `App::calm`).
- **The island** — [`src/app/desktop_clock/`](../src/app/desktop_clock/) runs the top-bar island on its own X11 thread. Its music controls: [`media.rs`](../src/app/desktop_clock/media.rs) asks the players over MPRIS on a thread of its own (a drag's or the wheel's many volumes sent as the latest one; a seek to the exact point by the track's id); [`browser_level.rs`](../src/app/desktop_clock/browser_level.rs) keeps a browser's volume, which is its level in the sound mixer ([`devices/loudness.rs`](../src/devices/loudness.rs)): over MPRIS a browser only repeats the last volume it was given, whatever its page does; [`turns.rs`](../src/app/desktop_clock/turns.rs) decides who pauses for whom and who comes back (a call, or something new started), apart from D-Bus so it's tested alone, with calls heard by [`devices/calls.rs`](../src/devices/calls.rs); [`x11/media_ctl.rs`](../src/app/desktop_clock/x11/media_ctl.rs) is the pointer on them, apart from X11 so it's tested alone (bars held until let go, the volume paced and shown before the player says so, the wheel, mute); [`paint/media_card.rs`](../src/app/desktop_clock/paint/media_card.rs) draws the card and finds what a click lands on. GNOME hides every window as its overview opens, so the island leaves above it, in the composite overlay ([`x11/above.rs`](../src/app/desktop_clock/x11/above.rs)), when GNOME Shell says it opens ([`src/overview.rs`](../src/overview.rs)). See [The island](log-time.md#the-island).
- **Subscriptions** — [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) manages all reactive background streams: network polling, session/login/foreign-account watchers, process scanner, screenshot watcher, device watcher, open-browser watcher, phone passkey events, single-instance IPC requests, timers, and keyboard/window events.
- **Update Router (`src/app/update/`)** — [`src/app/update/mod.rs`](../src/app/update/mod.rs) handles window/navigation messages and delegates domain logic to:
  - [`monitoring/`](../src/app/update/monitoring/) — Detector events, alerts, simulation, the Bocal/MOTD filters (`filters.rs`), and the hourly counts of ignored connections (`ignored.rs`)
  - [`ask.rs`](../src/app/update/ask.rs) — What a question's own controls do
  - [`vault.rs`](../src/app/update/vault.rs) — Lock/unlock, folder management, backups, password change, reset/erase
  - [`browsers.rs`](../src/app/update/browsers.rs) — Browser protection guide, auto-lock on close, launcher syncing
  - [`face.rs`](../src/app/update/face.rs) — Face unlock setup, enrollment, verification, forget
  - [`phone.rs`](../src/app/update/phone.rs) — Phone passkey pairing, QR/BLE events, password autofill
  - [`logtime.rs`](../src/app/update/logtime.rs) — Active session time state, school Intra calibration reference, and log export
  - [`focus/`](../src/app/update/focus/) — Focus timer (`timer.rs`), tasks (`tasks.rs`), notes (`notes.rs`), naming a note in the list (`naming.rs`), saving (`saving.rs`), and what waits to be saved when the session ends (`unsaved.rs`)
  - [`palette.rs`](../src/app/update/palette.rs), [`sidebar.rs`](../src/app/update/sidebar.rs), [`home.rs`](../src/app/update/home.rs), [`eyes.rs`](../src/app/update/eyes.rs) — Ctrl+P palette, sidebar, Home layout, Eyes Comfort
  - [`share/`](../src/app/update/share/) — Cluster Share state, events, peer/transfer commands, what goes on in the page's room (`room.rs`), and the Vault destination link
  - [`tours.rs`](../src/app/update/tours.rs) — The intro and What's new: their buttons, when What's new opens by itself, and how each one ends
  - [`logs.rs`](../src/app/update/logs.rs) — Audit log, bug reports, removal of the old detailed log
  - [`settings.rs`](../src/app/update/settings.rs) — Protection switches, presets, custom port rules, theme/accent
  - [`updates.rs`](../src/app/update/updates.rs) — App self-update, the update card's side in the app, and automatic Dev updates
  - [`gocryptfs.rs`](../src/app/update/gocryptfs.rs) — `gocryptfs` install and update
- **View Layer (`src/app/view/`)** — [`src/app/view/mod.rs`](../src/app/view/mod.rs) coordinates responsive layout and delegates rendering to:
  - [`chrome.rs`](../src/app/view/chrome.rs) — Title bar, macOS-style traffic lights, sidebar, status bar, working bar
  - [`home/`](../src/app/view/home/) — Home dashboard: widget cards that share one header (`cards.rs`, `cards_big.rs`, `focus_card.rs`, `share_card.rs`) and the grid (`grid.rs`)
  - [`monitor.rs`](../src/app/view/monitor.rs) — Monitor page and its status sheets
  - [`logtime/`](../src/app/view/logtime/) — Log time tab (`mod.rs`), charts (`drawings.rs`), day timeline (`session.rs`), the days of the week to choose from (`sheets.rs`)
  - [`share/`](../src/app/view/share/) — Cluster Share page, a room with everybody near you in it (`mod.rs`): what's under your light and the menus (`under.rs`), the light and the threads (`lights.rs`), and the Everyone and Transfers lists (`lists.rs`). Where people sit, and what moves, is worked out in [`src/app/room.rs`](../src/app/room.rs)
  - [`vault.rs`](../src/app/view/vault.rs) — The Vault page: the list, its notices (`vault/notices.rs`) and its right side about the picked item (`vault/side.rs`)
  - [`settings/`](../src/app/view/settings/) — Settings navigation, the Focus and Notes and Keyboard sections, and the **New** marks (`mod.rs`); the other sections each in a file (`general.rs`, `protection.rs`, `encryption.rs`, `share.rs`, `log_time.rs`, `island.rs`). A section's marks are saved as seen as soon as it's really on screen (not while the intro or a popup covers it, nor for a section only passed through on the way to another), and stay on screen for that visit, until Settings is left or its window hidden
  - [`island_preview.rs`](../src/app/view/island_preview.rs) — Settings › Island's preview: the island over the wallpaper, as the row pointed at makes it, drawn by the island's own painter (`desktop_clock/preview.rs`)
  - [`modals/`](../src/app/view/modals/) — Sheet container (`mod.rs`), the camera's sheet (`face.rs`) and the Focus task popup. They fade in and out as questions do. Every popup closes with **Done** or **Esc**
  - [`told.rs`](../src/app/told.rs) — What each alert says, the same in its window, on the island, in the app and on Monitor
  - [`said.rs`](../src/app/said.rs) — The one message at the bottom of the page: follows `App::notice`, green or red, and goes by itself
  - [`ask/`](../src/app/view/ask/) — Every question the app asks (passwords, confirmations, face unlock, the keyring), in one shape: what a question is and how it follows the app (`mod.rs`), its drawing (`draw.rs`), the questions themselves (`unlock.rs`, `vault.rs`, `person.rs`), your session and alerts (`watch.rs`), updates (`updates.rs`), Log time's popups (`hours.rs`), the setups for phone unlock (`phone.rs`, which also waits for the phone wherever it's asked), for browsers and folders (`guide.rs`) and for Log time (`start.rs`), with what only they draw (`setup.rs`: the dots, the phone's code, a week), and popups that only tell something (`about.rs`: How it works, Stop encrypting, Rest your eyes, Discord). Their signs and light are in [`signs.rs`](../src/app/signs.rs)
  - [`palette.rs`](../src/app/view/palette.rs) — Ctrl+P command palette
  - [`face_setup.rs`](../src/app/view/face_setup.rs) — Face unlock's setup
  - [`updates.rs`](../src/app/view/updates.rs) — How far an update's download is
  - [`welcome/`](../src/app/view/welcome/) — The tours over the whole window: the intro for someone new, and **What's new** after a big update (`mod.rs`): the steps that fill the window (`steps.rs`), and the panel the tools and What's new share (`panel.rs`), with the island drawn live by its own painter (`island.rs`) or a little picture (`demo.rs`)
  - [`widgets/`](../src/app/view/widgets/) — Shared buttons, toggles, segmented controls, glass cards, badges, glyphs, and `section_title` (serif section headings)

### Custom Visuals & Canvas Components
- [`src/app/glass.rs`](../src/app/glass.rs) — Ambient backdrop and frosted glass surfaces (GPU `wgpu` with `tiny-skia` software fallback). Popups and the Ctrl+P palette use the same tint and hairline as the island.
- [`src/app/halo.rs`](../src/app/halo.rs) — What a face check looks like: the face icon coming into focus over its light, and the band of light round the enrollment mirror.
- [`src/app/glow.rs`](../src/app/glow.rs) — The light in the main window: Vault rows opening and locking, a ticked task, the board with nothing left to do.
- [`src/app/credits.rs`](../src/app/credits.rs) — The people in Settings › General ("By Praxis Club") and the snow in the sponsor's title: it falls for a few seconds once it's in view, then only under the pointer, and asks for its own frames. Laid out in [`src/app/view/credits.rs`](../src/app/view/credits.rs).
- [`src/app/qr.rs`](../src/app/qr.rs) — In-app QR code canvas for phone passkey pairing/unlock.
- [`src/app/welcome.rs`](../src/app/welcome.rs) — The tours' steps, live background and fade-out blur. The intro is kept in `settings.ini` as `welcome_seen`, `beta_intro_revision` and `notice_accepted`: it plays on first launch, and again when `BETA_INTRO_REVISION` goes up. **What's new** is kept as `news_revision`: people who had Sauron already see it once each time `NEWS_REVISION` goes up.
- [`src/app/appicon.rs`](../src/app/appicon.rs) — Browser icon discovery and loading for the Vault UI.
- [`src/theme.rs`](../src/theme.rs), [`src/icons.rs`](../src/icons.rs), [`src/layers.rs`](../src/layers.rs) — Color palettes (light/dark + accents), Tabler icon font subset, layered overlay container, and `CleanCanvas` wrapper (resets OpenGL scissor rects and clears shared MSAA resolve textures to prevent `iced_wgpu` canvas ghosting). [`src/wheel.rs`](../src/wheel.rs) makes the mouse wheel glide: iced moves a page 60 pixels at each click, all at once, so the window's outermost widget hands every click on in small steps, one a frame, to whatever is under the pointer. Touchpads and Ctrl with the wheel go straight through; text editors gather the steps into lines (`by_lines`).

---

## 3. Configuration & Desktop Integration

Configuration is persisted atomically in `~/.config/sauron/settings.ini` (migrated automatically from legacy `~/.config/screenguard` when no vault is currently mounted):

- **Hardened storage** — Refuses symlinks on both the directory and file, enforces `0700` directory and `0600` file permissions, and writes atomically via temp file + rename.
- **Fallback recovery** — `Config::load_with_fallback` preserves valid keys and reports warnings if individual values are corrupted. When the file is there but can't be read, `Config::load_at_start` tries again for a second, then Sauron runs on the default settings and says which file it is; nothing is saved over it, and the next start reads it again.
- **Single-instance IPC** — [`src/instance.rs`](../src/instance.rs) uses a per-user Unix domain socket so launching Sauron a second time raises the existing window or forwards `--browser` unlock requests.
- **External tool isolation** — [`src/tools.rs`](../src/tools.rs) launches external binaries with a fixed `PATH` and sanitized environment, and enforces download size limits.

---

## Code Map

The files everything shares and the ways in. Each [feature guide](README.md) maps its own.

| File | Responsibility |
| --- | --- |
| [`src/main.rs`](../src/main.rs) | Binary entry point, `PR_SET_DUMPABLE`, `--browser`/`--alert`/CLI dispatch, Iced startup |
| [`src/lib.rs`](../src/lib.rs) | Library crate root and `THREAD_NAME` constant |
| [`src/cli.rs`](../src/cli.rs) | CLI argument parser (`--gui`, `--settings`, `--version`, `--help`; `--foreground` is handled in `main.rs`) |
| [`src/config/mod.rs`](../src/config/mod.rs) | `Config`, `ConfigError`, presets, custom port rules, load/save |
| [`src/config/paths.rs`](../src/config/paths.rs) | `AppPaths` resolution and legacy `screenguard` → `sauron` folder migration |
| [`src/config/types.rs`](../src/config/types.rs) | `ThemeMode`, `Accent`, `SecurityPreset`, `DEFAULT_VNC_LOG` |
| [`src/config/clock.rs`](../src/config/clock.rs) | `ClockPrefs`: the island's and Log time's settings |
| [`src/config/net_rules.rs`](../src/config/net_rules.rs) | Custom ports, ignored addresses, and which settings restart the network watcher |
| [`src/config/parse.rs`](../src/config/parse.rs), [`src/config/serialize.rs`](../src/config/serialize.rs) | Reading and writing `settings.ini` |
| [`src/config/storage.rs`](../src/config/storage.rs) | Symlink-safe directory/file checks and INI field parsers |
| [`src/config/tests.rs`](../src/config/tests.rs) | Config unit tests |
| [`src/instance.rs`](../src/instance.rs) | Single-instance lock and Unix socket IPC (`Show`, `Settings`, `Browser`) |
| [`src/shutdown.rs`](../src/shutdown.rs) | Shutdown hooks: catches `SIGTERM`/`SIGHUP`, an `exit` (Xlib's, when the display goes away) and the end of the window's loop (a quit, an update's restart, a panic, or the display going away). A stop signal, or a display that no longer answers (asked within 3 s, [`src/shutdown/display.rs`](../src/shutdown/display.rs)), means the session is ending, unless Sauron was asked to quit (Turn off and an update's restart say so themselves, before anything closes). Undoing for any exit (GNOME's banners, within 10 s) runs alongside the flushes for the session ending (notes and tasks not saved yet, Log time's logout, encrypted folders, within 60 s), so neither waits on the other |
| [`src/desktop.rs`](../src/desktop.rs) | Desktop entry and file-manager icon registration |
| [`src/picker.rs`](../src/picker.rs) | Native folder chooser dialog wrapper |
| [`src/tools.rs`](../src/tools.rs) | Sanitized `Command` builder and bounded HTTP downloader |
| [`src/theme.rs`](../src/theme.rs) | Light/dark/accent color palettes and Iced widget paint styles |
| [`src/icons.rs`](../src/icons.rs) | Embedded Tabler icon font subset (`assets/icons/tabler-icons.ttf`) |
| [`src/layers.rs`](../src/layers.rs) | Custom Iced overlay/layering container |
| [`src/wheel.rs`](../src/wheel.rs) | Smooth scrolling for the mouse wheel |
| [`src/inotify.rs`](../src/inotify.rs) | Reading the kernel's file events, for the camera, microphone and screenshot watchers |
| [`src/app/tests.rs`](../src/app/tests.rs), [`src/app/tests/`](../src/app/tests/) | End-to-end GUI state-machine tests, one file per feature, with shared fixtures in `support.rs` and drawing the window without a screen in `headless.rs` |
| [`tests/integration/m1_config_audit_cli.rs`](../tests/integration/m1_config_audit_cli.rs) | Integration tests for config, audit log, and CLI |
| [`tests/integration/m1_net_watch.rs`](../tests/integration/m1_net_watch.rs), [`tests/integration/m1_vault.rs`](../tests/integration/m1_vault.rs) | Integration tests for the network watcher and the vault |
