<div align="center">
  <img src="assets/sauron.png" alt="Sauron logo" width="96" height="96" />
  <h1>Sauron</h1>
  <p><strong>Security, privacy, and daily workflow companion for Linux workstations — built for 1337 Rabat.</strong></p>

  <p>
    <a href="https://github.com/Praxis1337/Sauron/releases"><img src="https://img.shields.io/github/v/release/Praxis1337/Sauron?include_prereleases&style=flat-square&label=Release" alt="GitHub Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square" alt="MIT License" /></a>
    <img src="https://img.shields.io/badge/Platform-Linux%20x86__64-informational?style=flat-square" alt="Linux x86_64" />
    <img src="https://img.shields.io/badge/Rust-1.90%2B-orange.svg?style=flat-square" alt="Rust 1.90+" />
    <a href="https://discord.gg/jwWfYKFNkX"><img src="https://img.shields.io/badge/Discord-PRAXIS%20Club-5865F2?style=flat-square&logo=discord&logoColor=white" alt="PRAXIS Club Discord" /></a>
  </p>

  <p>
    <a href="https://github.com/Praxis1337/Sauron/releases">Download for Linux</a> ·
    <a href="#screenshots">Screenshots</a> ·
    <a href="#features">Features</a> ·
    <a href="#quick-start">Quick Start</a> ·
    <a href="#building-from-source">Build from Source</a> ·
    <a href="docs/README.md">Documentation</a> ·
    <a href="https://discord.gg/jwWfYKFNkX">Discord</a>
  </p>
</div>

---

**Sauron** is a native Linux desktop application built and maintained by the **PRAXIS community** for students sharing workstations at **1337 Rabat**. It brings session time tracking, local-network file sharing, real-time privacy alerts, encrypted folders and browser profiles, focus tools, and eye comfort into one lightweight Rust desktop app, with a top-bar island that keeps the essentials in view.

<p align="center">
  <img src="assets/screenshots/home.png" alt="Sauron Home Dashboard" width="90%" />
</p>

---

## Screenshots

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/logtime.png" alt="Log Time" />
      <br />
      <strong>Log Time</strong> — Daily &amp; weekly active session tracking with lock-break exclusion
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/focus.png" alt="Focus &amp; Flow" />
      <br />
      <strong>Focus &amp; Flow</strong> — Kanban tasks, Markdown notes, and Sprint/Pomodoro timer
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/vault.png" alt="Encrypted Vault" />
      <br />
      <strong>Encrypted Vault</strong> — In-place <code>gocryptfs</code> folders &amp; protected browser profiles
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/share.png" alt="Cluster Share" />
      <br />
      <strong>Cluster Share</strong> — Encrypted LAN transfers with 6-digit PIN verification
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="assets/screenshots/monitor.png" alt="Privacy Watch" width="56%" />
      <br />
      <strong>Privacy Watch</strong> — Real-time alerts for screenshots, camera/mic use, and remote access
    </td>
  </tr>
</table>

---

## Features

| Module | What it does | Guide |
| :--- | :--- | :--- |
| **Log Time** | Tracks active workstation time across today, this week, and this month, automatically excluding screen-lock breaks. Can follow 1337 Attendo's counted days and show its history. | [Log time guide](docs/log-time.md) |
| **Island** | A pill in GNOME's top bar (X11) with the date, time and today's Log time. It shows one thing at a time: a Focus timer, music, a file transfer, an alert or an eye-break warning. Click it for the Today card: your notifications beside the month and this week's hours. Monitor alerts, eye-break warnings and Share offers can be answered right from it. Music gets previous, play and next, a seek bar and volume; it pauses during calls, or when you start something else, and resumes after (both can be turned off). | [The island](docs/log-time.md#the-island) |
| **Privacy Watch** | Real-time alerts (in the island, or as pop-ups) and an activity feed for screenshots, screen sharing/recording, camera & mic use, foreign logins, and remote connections (SSH, VNC, RDP). | [Monitor guide](docs/privacy-watch.md) |
| **Encrypted Vault** | In-place `gocryptfs` folder encryption and guided browser profile protection with automatic re-locking when a browser closes. | [Vault guide](docs/encrypted-vault.md) · [Browser setup](docs/browser-encryption.md) |
| **Unlock Methods** | Unlock vaults using a **vault password**, a **phone passkey** (FIDO2/CTAP2 hybrid QR + Bluetooth), or **face unlock** on compatible IR cameras. | [Unlock methods](docs/unlock-methods.md) |
| **Cluster Share** | Peer-to-peer LAN transfers for files, folders, and text between campus posts using a 6-digit PIN (SPAKE2 + AES-256-GCM) with zero cloud uploads. | [Cluster Share guide](docs/share.md) |
| **Focus & Flow** | Flow, Sprint, and Pomodoro timers paired with plain-Markdown tasks (`Tasks.md`). The running timer shows in the island, with Pause, +5 min and Stop. | — |
| **Notes** | Plain-Markdown notes in folders, with `[[links]]`, a graph and a trash to restore from. They live in `~/.local/share/sauron/focus`, which opens in Obsidian as it is. | — |
| **Eyes Comfort** | Non-gamma X11 click-through screen dimming, color tints (Warm, Candle, Cool blue, Soft sage, Rose), and lock-aware 20-20-20 break reminders, with a 30-second warning in the island. | [Eyes Comfort guide](docs/eyes-comfort.md) |
| **Signed Updates** | Ed25519-signed self-updates with SHA-256 verification, a private (`0600`), rotated audit log, and sanitized bug report generation. | [Updates & Releases](docs/updates-and-releases.md) |

**One look, calm by default.** Popups, the Ctrl+P palette and the island share the same frosted glass. What a version adds carries a **New** mark in Settings until you've seen that section once. Every popup closes with **Done** or **Esc**. **Settings → General → Reduce motion** stops sliding and fading across the app and the island, and follows GNOME's animation setting until you change it.

### Security & Privacy Notes

- **Session grace period:** After entering your vault password, an in-memory **3-minute grace period** allows unlocking folders and browsers without re-prompting. Sensitive actions (password changes, managing Face/Phone unlock, or removing encryption) always re-prompt.
- **Process hardening:** Sauron disables core dumps and `ptrace` attachment (`PR_SET_DUMPABLE = 0`) at startup to help protect in-memory secrets from same-user inspection.
- **Threat model:** While a vault is unlocked, an administrator with `root` access on the host can read mounted plaintext files. Face unlock stores a copy of the vault password in the desktop Secret Service keyring. If initial setup retains a backup on `/goinfre`, that backup remains unencrypted until you remove it. See [VAULT.md](VAULT.md) for recovery details.
- **Monitoring scope:** Privacy Watch coverage depends on what the Linux kernel and desktop session expose to your user account.

---

## Quick Start

### Download Prebuilt Binary (Linux x86_64)

1. Download `sauron-linux-x86_64.tar.gz` from the [GitHub Releases](https://github.com/Praxis1337/Sauron/releases) page.
2. Copy the SHA-256 checksum from the release notes into `<checksum>` below to verify, extract, and launch Sauron as your user:

```bash
echo "<checksum>  sauron-linux-x86_64.tar.gz" | sha256sum -c && \
  tar -xzf sauron-linux-x86_64.tar.gz && \
  ./sauron
```

### CLI Options

When started from a terminal, Sauron automatically detaches into the background so closing the terminal will not stop it. Running `./sauron` again brings the existing window forward.

```text
Usage: sauron [OPTIONS]

Options:
  --gui           Open Home (default)
  --settings      Open Settings
  --foreground    Stay attached to the terminal
  --version, -V   Print version information and exit
  --help, -h      Print this help information
```

---

## Building from Source

### Prerequisites

- **Rust toolchain:** Rust **1.90** or newer
- **System build dependencies (Debian/Ubuntu):**
  ```bash
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libdbus-1-dev libudev-dev
  ```
- **Runtime dependencies for Vault encryption:** `rsync`, `/dev/fuse` with `fusermount3` (or `fusermount`), and `gocryptfs` (can be installed per-user directly from **Settings → Encryption**).

### Build & Install

```bash
git clone https://github.com/Praxis1337/Sauron.git
cd Sauron

# Build the release binary
cargo build --release --locked

# Optional: install binary, desktop entry, icon, and autostart entry for the current user
python3 install-user.py
```

`install-user.py` installs the binary to `~/.local/share/sauron-app/bin/sauron`, registers the `.desktop` launcher and icon, and configures autostart on graphical login.

### Running Checks & Tests

```bash
cargo fmt --check
cargo clippy --locked --all-targets
cargo test -j 2
```

For live FUSE mount round-trip verification (requires `/dev/fuse`), see [VAULT.md](VAULT.md).

---

## Documentation

Full technical guides, security models, and codebase maps live in [`docs/`](docs/README.md):

- [Architecture & UI](docs/architecture.md) — Process modes, Iced MVU layout, configuration, and single-instance IPC
- [Privacy Watch](docs/privacy-watch.md) — Network, session, device, and screenshot detectors
- [Log Time](docs/log-time.md) — Active session tracking, lock detection, Attendo, and the top-bar island
- [Encrypted Vault](docs/encrypted-vault.md) & [VAULT.md](VAULT.md) — `gocryptfs` encryption, backups, and recovery
- [Browser Encryption](docs/browser-encryption.md) — Protected browser profile wrapping and auto-lock
- [Unlock Methods](docs/unlock-methods.md) — Phone passkey (FIDO2/BLE) and local ONNX face unlock
- [Cluster Share](docs/share.md) — LAN peer discovery and encrypted transfers
- [Eyes Comfort](docs/eyes-comfort.md) — Screen dimming overlay and 20-20-20 break timer
- [Logging & Auditing](docs/logging-and-auditing.md) — Audit log and bug reports
- [Maintainer Guide](MAINTAINERS.md) — Release checklist, changelogs, and CI publishing

---

## Support & Contributing

- **Bug reports:** Join the [PRAXIS Club Discord](https://discord.gg/jwWfYKFNkX) and share your Sauron version, steps to reproduce, and what happened. To attach diagnostics, open **Settings → General → Help → Bug report → Open…** (saved at `~/.local/share/sauron/bug-report.txt`) and review the file before sharing.
- **Feature requests:** Share concrete campus workflow ideas in the Discord server — Sauron's roadmap is driven by what 1337 Rabat students need on their posts.
- **Pull requests:** Contributions of code, bug fixes, tests, and documentation are always welcome. Make sure `cargo fmt --check` and `cargo test -j 2` pass before opening a PR.

---

## License & Credits

Maintained by the **PRAXIS community** for **1337 Rabat**. Thanks to **SolarianStar** and all Sauron contributors.

- Released under the [MIT License](LICENSE).
- Interface icons from [Tabler Icons](assets/icons/LICENSE).
- Face unlock models from [InsightFace](https://github.com/deepinsight/insightface) (shared for non-commercial use) and the [OpenCV Model Zoo](https://github.com/opencv/opencv_zoo). Only face unlock uses and downloads them.
