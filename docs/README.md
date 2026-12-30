# Sauron Documentation

Welcome to the technical and feature documentation for **Sauron** (*Background Environment Audit Utility — Cold-State Edition*).

Each guide below explains how a feature works, its security and privacy model, and maps every part of the feature to the exact source files and tests in the codebase.

---

## Feature Documentation Index

| Feature | Guide | Summary | Primary Code Paths |
| --- | --- | --- | --- |
| **How Sauron works** | [how-it-works.md](how-it-works.md) | Start here: maps of the program, opening a protected browser and sending a file, then the hardest problems and how they were solved | [`src/main.rs`](../src/main.rs), [`src/app/`](../src/app/) |
| **Architecture & UI** | [architecture.md](architecture.md) | Entry points, CLI, Iced MVU app structure, theming, configuration, single-instance lock, desktop integration | [`src/main.rs`](../src/main.rs), [`src/lib.rs`](../src/lib.rs), [`src/app/`](../src/app/), [`src/config/`](../src/config/) |
| **Privacy Watch** | [privacy-watch.md](privacy-watch.md) | Real-time detection of remote connections (VNC/SSH/remote-support tools/custom), sessions & logins, foreign accounts, screen-sharing apps, screenshots, camera & microphone, and alert popups | [`src/net_watch/`](../src/net_watch/), [`src/screenshots/`](../src/screenshots/), [`src/devices/`](../src/devices/), [`src/procs.rs`](../src/procs.rs), [`src/sessions.rs`](../src/sessions.rs), [`src/logins.rs`](../src/logins.rs), [`src/foreign.rs`](../src/foreign.rs), [`src/popup.rs`](../src/popup.rs), [`src/glass_card/`](../src/glass_card/) |
| **Log Time & the island** | [log-time.md](log-time.md) | Active session duration tracking (excluding locked screen time), multi-post iSCSI `$HOME` logout recovery, segmented timeline, Attendo, and the top-bar island (Today card with notifications, Focus timer, music, alerts) | [`src/logtime/`](../src/logtime/), [`src/app/update/logtime.rs`](../src/app/update/logtime.rs), [`src/app/view/logtime/`](../src/app/view/logtime/), [`src/app/desktop_clock/`](../src/app/desktop_clock/) |
| **Encrypted Vault** | [encrypted-vault.md](encrypted-vault.md) | In-place `gocryptfs` folder encryption, verified import/sync, backup strategy, space estimation, password rotation, reset/erase, and pinned `gocryptfs` installer | [`src/vault.rs`](../src/vault.rs), [`src/vault/overlay/`](../src/vault/overlay/), [`src/vault/backup.rs`](../src/vault/backup.rs), [`src/vault/space.rs`](../src/vault/space.rs), [`src/vault/installer.rs`](../src/vault/installer.rs), [`src/vault/reset.rs`](../src/vault/reset.rs) |
| **Browser Encryption** | [browser-encryption.md](browser-encryption.md) | Guided profile encryption for 11 Linux browsers, cache exclusion/cleanup, `.desktop` launcher wrapping, and automatic re-locking when a browser closes | [`src/browsers/`](../src/browsers/), [`src/app/update/browsers.rs`](../src/app/update/browsers.rs), [`src/app/view/browser_setup.rs`](../src/app/view/browser_setup.rs) |
| **Unlock Methods** | [unlock-methods.md](unlock-methods.md) | Phone passkey unlock (FIDO2/CTAP2 hybrid QR + Bluetooth + PRF + AES-256-GCM) and legacy Face unlock (IR camera, SCRFD/ArcFace ONNX, Secret Service keyring) | [`src/phone.rs`](../src/phone.rs), [`src/vault/phone.rs`](../src/vault/phone.rs), [`src/face/`](../src/face/), [`src/vault/face.rs`](../src/vault/face.rs) |
| **Cluster Share** | [share.md](share.md) | Peer-to-peer LAN file, folder, and text transfer across cluster posts using SPAKE2 6-digit PIN auth, AES-256-GCM streaming, resume, and optional Vault destination | [`src/share/`](../src/share/), [`src/app/update/share/`](../src/app/update/share/), [`src/app/view/share/`](../src/app/view/share/), [`src/app/view/home/`](../src/app/view/home/) |
| **Eyes Comfort** | [eyes-comfort.md](eyes-comfort.md) | Whole-screen dimming & color tints (white keeps at least 55% of its brightness), Home quick slider, and lock-aware 20-20-20 eye-break reminder popup | [`src/eye_comfort/`](../src/eye_comfort/), [`src/eye_popup.rs`](../src/eye_popup.rs), [`src/app/update/eyes.rs`](../src/app/update/eyes.rs), [`src/app/view/eyes.rs`](../src/app/view/eyes.rs) |
| **Focus and Notes** | [focus-and-notes.md](focus-and-notes.md) | Focus timer, task board and notes as Markdown files, when edits are saved, and what happens when another app changes them | [`src/focus/`](../src/focus/), [`src/app/focus.rs`](../src/app/focus.rs), [`src/app/update/focus/`](../src/app/update/focus/), [`src/app/view/focus.rs`](../src/app/view/focus.rs) |
| **Logging & Auditing** | [logging-and-auditing.md](logging-and-auditing.md) | Plaintext hardened audit log and sanitized bug report generation | [`src/audit.rs`](../src/audit.rs), [`src/report.rs`](../src/report.rs) |
| **Signed Updates & Releases** | [updates-and-releases.md](updates-and-releases.md) | Ed25519-signed release verification, SHA-256 checks, atomic self-replacement, release notes & hero banners, and the CI/R2 publishing pipeline | [`src/updates.rs`](../src/updates.rs), [`src/app/banner.rs`](../src/app/banner.rs), [`.github/workflows/publish.yml`](../.github/workflows/publish.yml) |

---

## Other Repository Docs

- [Project README](../README.md) — User-facing overview, installation, and community roadmap.
- [VAULT.md](../VAULT.md) — Operational reference for encrypted directories, recovery, and live FUSE testing.
- [MAINTAINERS.md](../MAINTAINERS.md) — Release checklist, `release/notes.txt` format, and update banner guidelines.
- [Face Test Fixtures](../tests/fixtures/face/README.md) — Reference inputs/outputs for CLAHE, SFace alignment, and NumPy vector tests.

---

## Quick Codebase Layout

```text
src/
├── main.rs                  # Binary entry point, CLI dispatch, --alert / --eye-break / --eye-guard / --update-card / --browser modes, Iced bootstrap
├── lib.rs                   # Library crate root exposing all core domain modules
├── app/                     # Iced GUI application (MVU: state, subscriptions, update/, view/)
│   ├── mod.rs               # App struct, initialization (App::new), title, theme, view dispatch
│   ├── types.rs             # Msg, Switch, Modal, setup wizard enums, BrowserInfo, AreaStats
│   ├── helpers.rs           # Core App plumbing (settings save, audit log, opening sheets, theme)
│   ├── alerts.rs, pass_grace.rs, vault_state.rs, browser_guide.rs, face_phone.rs, system.rs, motion.rs
│   ├── desktop_clock/       # The top-bar island: X11 loop (x11/), drawing (paint/), notifications (notify/), music
│   ├── subscriptions.rs     # Background event streams (network, sessions, logins, devices, screenshots, phone)
│   ├── banner.rs            # Release banner decoding/rounding & update/gocryptfs background checks
│   ├── update/              # Domain-separated App::update message handlers
│   ├── view/                # Domain-separated UI views, sheets, setup wizards, reusable widgets
│   ├── focus.rs, focus_graph.rs # Focus and Notes: their state and rules, and the notes graph
│   └── glass.rs, halo.rs, glow.rs, credits.rs, qr.rs, story.rs, welcome.rs, appicon.rs
├── config/                  # Paths, legacy migration, typed config, atomic INI persistence
├── net_watch/               # /proc/net/tcp* + x11vnc log monitoring & GitHub SSH CIDR ranges
├── screenshots/             # X11 RECORD/SHM/XRes, D-Bus portal/Shell, and saved capture file watchers
├── devices/                 # Camera (sysfs/inotify) and microphone (PulseAudio/PipeWire/ALSA) watchers
├── logtime/                 # Active session & screen-lock tracker, fsync store, and Intra calibration math
├── browsers/                # Browser registry, profile/cache sizing, .desktop launcher wrapping
├── vault/                   # gocryptfs overlay, backups, space estimation, installer, reset, phone/face keys
├── share/                   # LAN peer discovery, SPAKE2 + AES-256-GCM transport, resumable file/folder/text transfer
├── eye_comfort/             # Screen dimming/tint through the colour tables, or a click-through window where they can't & 20-20-20 break timer state machine
├── face/                    # Pure-Rust ONNX face pipeline (camera, SCRFD, ArcFace, keyring; CLAHE, YuNet and SFace for older profiles; one camera session in session/)
├── glass_card/              # What the update card, alert, eye break and its note are made of: live glass, motion, the window
├── update_card/             # The update card: what it shows, and its link to the app
├── focus/                   # Tasks.md and notes files: tasks, notes, links, trash
├── shutdown.rs, shutdown/   # Exit hooks run however Sauron stops (quit, signals, the display going away, a panic)
└── audit.rs, cli.rs, desktop.rs, eye_popup.rs, foreign.rs, home_layout.rs, icons.rs, inotify.rs, instance.rs, layers.rs,
    logins.rs, overview.rs, phone.rs, picker.rs, popup.rs, procs.rs, report.rs, sessions.rs, sidebar.rs, theme.rs, tools.rs,
    updates.rs, wheel.rs
```
