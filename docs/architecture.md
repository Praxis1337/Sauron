# Architecture & UI

> Back to [Documentation Index](README.md)

Sauron is structured as a **library crate (`sauron`)** containing all core security, monitoring, encryption, and storage logic, paired with a **binary crate (`src/main.rs`)** that drives the desktop GUI (built with `iced 0.14`), always-on-top alert popups, and browser launcher shim.

---

## 1. Entry Points & Process Modes

At startup, [`src/main.rs`](../src/main.rs) disables core dumps and `ptrace` attachment via `prctl(PR_SET_DUMPABLE, 0)` so folder passwords in memory cannot be read by other processes of the same user. It then dispatches into one of four modes:

1. **Protected browser launcher (`sauron --browser <id> [args...]`)** — Checks if the browser's encrypted profile is already unlocked; if so, launches the browser directly. If locked, asks the running Sauron instance to unlock and open it (or starts Sauron if not running).
2. **Alert popup helper (`sauron --alert <mode> [button]`)** — Runs a lightweight, always-on-top alert window ([`src/popup.rs`](../src/popup.rs)) spawned by the main GUI so alerts appear above full-screen or unfocused windows.
3. **Command output** — Prints the version (`-V` / `--version`) or usage information (`-h` / `--help`) via [`src/cli.rs`](../src/cli.rs).
4. **Main GUI (`run_gui`)** — Claims the single-instance lock ([`src/instance.rs`](../src/instance.rs)). If another copy is running, `--settings` opens its Settings page. Started from a terminal, it then forks into the background (`detach`: `setsid`, output to `/dev/null`) and gives the terminal back at once, so closing the terminal doesn't stop Sauron; `--foreground` keeps it attached. At login it starts with its window hidden. It then resolves and migrates paths ([`src/config/paths.rs`](../src/config/paths.rs)), registers the desktop icon ([`src/desktop.rs`](../src/desktop.rs)), loads configuration ([`src/config/mod.rs`](../src/config/mod.rs)), and launches the transparent, borderless Iced window.

---

## 2. Iced MVU Application (`src/app/`)

The GUI follows Iced's **Model–View–Update (MVU)** pattern, split into focused modules:

- **Model & Bootstrap** — [`src/app/mod.rs`](../src/app/mod.rs) defines `App` state, `App::new`, `App::title`, `App::theme`, and `App::view`, plus `off_runtime` helpers that run blocking work on dedicated OS threads so quitting never stalls on Tokio's blocking pool.
- **Types & Messages** — [`src/app/types.rs`](../src/app/types.rs) holds `Msg`, `Switch`, `Modal`, wizard state enums (`Setup`, `Guide`, `PhoneStep`), `BrowserInfo`, `VaultPick`, `UnlockHow`, `PhoneRun`, `AreaStats`, and `FeedItem`.
- **Subscriptions** — [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) manages all reactive background streams: network polling, session/login/foreign-account watchers, process scanner, screenshot watcher, device watcher, open-browser watcher, phone passkey events, single-instance IPC requests, timers, and keyboard/window events.
- **Update Router (`src/app/update/`)** — [`src/app/update/mod.rs`](../src/app/update/mod.rs) handles window/navigation messages and delegates domain logic to:
  - [`monitoring.rs`](../src/app/update/monitoring.rs) — Detector events, alerts, activity feed, simulation
  - [`vault.rs`](../src/app/update/vault.rs) — Lock/unlock, folder management, backups, password change, reset/erase
  - [`browsers.rs`](../src/app/update/browsers.rs) — Browser protection guide, auto-lock on close, launcher syncing
  - [`face.rs`](../src/app/update/face.rs) — Face unlock setup, enrollment, verification, forget
  - [`phone.rs`](../src/app/update/phone.rs) — Phone passkey pairing, QR/BLE events, password autofill
  - [`logtime.rs`](../src/app/update/logtime.rs) — Active session time state, school Intra calibration reference, and log export
  - [`share/`](../src/app/update/share/) — Cluster Share state, events, peer/transfer commands, and Vault destination link
  - [`logs.rs`](../src/app/update/logs.rs) — Audit log, bug reports, removal of the old detailed log
  - [`updates_settings.rs`](../src/app/update/updates_settings.rs) — App updates, `gocryptfs` install/update, presets, toggles, custom port rules, theme/accent
- **View Layer (`src/app/view/`)** — [`src/app/view/mod.rs`](../src/app/view/mod.rs) coordinates responsive layout and delegates rendering to:
  - [`chrome.rs`](../src/app/view/chrome.rs) — Title bar, macOS-style traffic lights, sidebar, status bar, working bar
  - [`home/`](../src/app/view/home/) — Home/Monitor dashboard (`mod.rs`), interactive Share card (`share_card.rs`, `share_canvas.rs`), live Log time card, and status sheet
  - [`logtime/`](../src/app/view/logtime/) — Log time tab (Today/Week/Month cards, weekly bar chart, striped Today timeline, session events & Intra calibration)
  - [`share/`](../src/app/view/share/) — Cluster Share tab (`mod.rs`), peer discovery grid (`peers.rs`), and active/recent transfers (`transfers.rs`)
  - [`vault.rs`](../src/app/view/vault.rs) — Vault split view and item inspector
  - [`settings.rs`](../src/app/view/settings.rs) — Settings navigation and sections
  - [`modals.rs`](../src/app/view/modals.rs) — Sheet container, alert sheets, password/confirmation forms
  - [`browser_setup.rs`](../src/app/view/browser_setup.rs), [`face_setup.rs`](../src/app/view/face_setup.rs), [`phone_setup.rs`](../src/app/view/phone_setup.rs) — Guided setup wizards
  - [`updates.rs`](../src/app/view/updates.rs) — Update check and hero-banner release sheet
  - [`welcome.rs`](../src/app/view/welcome.rs) — Post-update welcome screen
  - [`widgets.rs`](../src/app/view/widgets.rs) — Shared buttons, toggles, segmented controls, glass cards, badges, glyphs

### Custom Visuals & Canvas Components
- [`src/app/glass.rs`](../src/app/glass.rs) — Ambient backdrop and frosted glass surfaces (GPU `wgpu` with `tiny-skia` software fallback).
- [`src/app/halo.rs`](../src/app/halo.rs) — Animated Halo ring used during face enrollment/verification.
- [`src/app/qr.rs`](../src/app/qr.rs) — In-app QR code canvas for phone passkey pairing/unlock.
- [`src/app/story.rs`](../src/app/story.rs) — Animated illustrations for guided setup flows.
- [`src/app/welcome.rs`](../src/app/welcome.rs) — Live welcome animation state and fade-out blur transition (persisted via `welcome_seen` in `settings.ini` so it plays once on first launch).
- [`src/app/appicon.rs`](../src/app/appicon.rs) — Browser icon discovery and loading for the Vault UI.
- [`src/theme.rs`](../src/theme.rs), [`src/icons.rs`](../src/icons.rs), [`src/layers.rs`](../src/layers.rs) — Color palettes (light/dark + accents), Tabler icon font subset, layered overlay container, and `CleanCanvas` wrapper (resets OpenGL scissor rects and clears shared MSAA resolve textures to prevent `iced_wgpu` canvas ghosting).

---

## 3. Configuration & Desktop Integration

Configuration is persisted atomically in `~/.config/sauron/settings.ini` (migrated automatically from legacy `~/.config/screenguard` when no vault is currently mounted):

- **Hardened storage** — Refuses symlinks on both the directory and file, enforces `0700` directory and `0600` file permissions, and writes atomically via temp file + rename.
- **Fallback recovery** — `Config::load_with_fallback` preserves valid keys and reports warnings if individual values are corrupted.
- **Single-instance IPC** — [`src/instance.rs`](../src/instance.rs) uses a per-user Unix domain socket so launching Sauron a second time raises the existing window or forwards `--browser` unlock requests.
- **External tool isolation** — [`src/tools.rs`](../src/tools.rs) launches external binaries with a fixed `PATH` and sanitized environment, and enforces download size limits.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/main.rs`](../src/main.rs) | Binary entry point, `PR_SET_DUMPABLE`, `--browser`/`--alert`/CLI dispatch, Iced startup |
| [`src/lib.rs`](../src/lib.rs) | Library crate root and `THREAD_NAME` constant |
| [`src/cli.rs`](../src/cli.rs) | CLI argument parser (`--gui`, `--settings`, `--version`, `--help`; `--foreground` is handled in `main.rs`) |
| [`src/config/mod.rs`](../src/config/mod.rs) | `Config`, `ConfigError`, presets, custom port rules, load/save |
| [`src/config/paths.rs`](../src/config/paths.rs) | `AppPaths` resolution and legacy `screenguard` → `sauron` folder migration |
| [`src/config/types.rs`](../src/config/types.rs) | `ThemeMode`, `Accent`, `SecurityPreset`, `DEFAULT_VNC_LOG` |
| [`src/config/storage.rs`](../src/config/storage.rs) | Symlink-safe directory/file checks and INI field parsers |
| [`src/config/tests.rs`](../src/config/tests.rs) | Config unit tests |
| [`src/instance.rs`](../src/instance.rs) | Single-instance lock and Unix socket IPC (`Show`, `Browser`) |
| [`src/desktop.rs`](../src/desktop.rs) | Desktop entry and file-manager icon registration |
| [`src/picker.rs`](../src/picker.rs) | Native folder chooser dialog wrapper |
| [`src/tools.rs`](../src/tools.rs) | Sanitized `Command` builder and bounded HTTP downloader |
| [`src/theme.rs`](../src/theme.rs) | Light/dark/accent color palettes and Iced widget paint styles |
| [`src/icons.rs`](../src/icons.rs) | Embedded Tabler icon font subset (`assets/icons/tabler-icons.ttf`) |
| [`src/layers.rs`](../src/layers.rs) | Custom Iced overlay/layering container |
| [`src/app/tests.rs`](../src/app/tests.rs) | End-to-end GUI state-machine unit tests |
| [`tests/integration/m1_config_audit_cli.rs`](../tests/integration/m1_config_audit_cli.rs) | Integration tests for config, audit log, and CLI |
