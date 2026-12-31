<div align="center">

<img src="assets/sauron.png" width="120" alt="Sauron logo" />

# Sauron

### Your hours, your files and your privacy, on a post you share with everyone

**No `sudo` · No GNOME extensions · No cloud · One native Rust app for the 1337 Rabat clusters**

[![Release](https://img.shields.io/github/v/release/Praxis1337/Sauron?include_prereleases&filter=build-*&style=for-the-badge&label=Release&labelColor=2b2b2b&color=DA7756)](https://github.com/Praxis1337/Sauron/releases)
[![Platform](https://img.shields.io/badge/Platform-Linux%20x86__64-2b2b2b?style=for-the-badge&logo=linux&logoColor=DA7756)](#install)
[![Rust](https://img.shields.io/badge/Rust-1.90%2B-2b2b2b?style=for-the-badge&logo=rust&logoColor=DA7756)](#build-from-source)
[![UI](https://img.shields.io/badge/UI-iced%200.14-2b2b2b?style=for-the-badge)](https://iced.rs)
[![Install](https://img.shields.io/badge/Install-100%25%20User--Space-2b2b2b?style=for-the-badge)](#install)
[![Updates](https://img.shields.io/badge/Updates-Ed25519%20signed-2b2b2b?style=for-the-badge)](docs/updates-and-releases.md)
[![Discord](https://img.shields.io/badge/Discord-PRAXIS%20Club-2b2b2b?style=for-the-badge&logo=discord&logoColor=5865F2)](https://discord.gg/jwWfYKFNkX)
[![License](https://img.shields.io/badge/License-MIT-2b2b2b?style=for-the-badge)](LICENSE)

<br/>

> *"I left my post for two minutes. Did my hours count, who just took a screenshot, and is my browser still open for anyone to read?"*

<br/>

<img src="assets/screenshots/island.webp" width="860" alt="The island in the top bar: a message arrives, the Today card, the Focus timer and the music player open out of it, then the pill is slid to dim the screen" />

<sub><b>New in 0.8.0-beta: the island.</b> Your day, your messages, your timer and your music, in the top bar.</sub>

<a href="assets/videos/sauron-0.8.0-beta.mp4"><b>▶ Watch everything new in 0.8.0-beta</b></a> <sub>(75 seconds, no sound)</sub>

</div>

---

> [!CAUTION]
> ## Read this before you encrypt anything
>
> 1. **There is no password reset.** Files in the Vault open with your vault password. If you forget it and have no phone or face unlock set up, they are gone for good.
> 2. **Keep a backup** of anything you can't lose. If setup keeps an unencrypted copy of a folder on `/goinfre`, it stays readable until you delete it.
> 3. **An open folder is readable.** While a folder is unlocked, an administrator with `root` on that post can read it. Lock it when you're done.
> 4. **No warranty.** Sauron is free software under the [MIT License](LICENSE), provided "as is". Read [VAULT.md](VAULT.md) to see how recovery works.

---

## Table of Contents

1. [Why Sauron Exists](#why-sauron-exists)
2. [Visual Showcase](#visual-showcase)
3. [Install](#install)
4. [Keyboard Shortcuts](#keyboard-shortcuts)
5. [Useful Stuff to Know](#useful-stuff-to-know)
6. [Complete Feature Breakdown](#complete-feature-breakdown)
7. [Tech Stack](#tech-stack)
8. [Repository Structure](#repository-structure)
9. [Command Line](#command-line)
10. [Build from Source](#build-from-source)
11. [Troubleshooting & Uninstall](#troubleshooting--uninstall)
12. [Documentation](#documentation)
13. [Contributing & Credits](#contributing--credits)

---

## Why Sauron Exists

A cluster post isn't your computer. You sit down, log in, work, and leave it to the next person:

- **You can't tell who is watching.** Someone can connect to the post, take a screenshot or turn on the camera, and nothing tells you.
- **Your browser profile is just a folder.** Your passwords, cookies and history sit in your home folder, unencrypted.
- **Your hours are a guess.** Locked time doesn't count, and you find out on the portal the next day.
- **Sending a file to the post beside you** means uploading it to the internet first.
- **No `sudo`, and GNOME extensions are locked**, so the usual tools can't be installed.

**Sauron** handles all of it in one app that runs as your own user. The **PRAXIS community** builds and maintains it for students at **1337 Rabat**.

---

## Visual Showcase

<div align="center">

<img src="assets/screenshots/home.png" width="860" alt="Home, with cards for Log time, Eyes, Vault, Share and Focus" />

| Log time | Focus |
| :---: | :---: |
| <img src="assets/screenshots/logtime.png" width="420" alt="Log time: today, this week and the weekly goal" /> | <img src="assets/screenshots/focus.png" width="420" alt="Focus: a task board with a timer" /> |
| Your real hours, without the locked time | Tasks and a timer, saved as Markdown |

| Vault | Monitor |
| :---: | :---: |
| <img src="assets/screenshots/vault.png" width="420" alt="Vault: protected browsers and folders, open or locked" /> | <img src="assets/screenshots/monitor.png" width="420" alt="Monitor: two things to review" /> |
| Browsers and folders, each with its own lock | Who connected, and what looked at your screen |

| Share | Eyes |
| :---: | :---: |
| <img src="assets/screenshots/share.png" width="420" alt="Share: the people nearby as lights around yours, and your code" /> | <img src="assets/screenshots/eyes.png" width="420" alt="Eyes: a card of light to slide, and the time to the next break" /> |
| Press who gets it, type their 6-digit code | Slide the light to dim the screen, and eye breaks |

<sub>Every name, number and file in these pictures is made up.</sub>

</div>

---

## Install

### 1. Download it

| Channel | For | Updates | |
| :--- | :--- | :--- | :--- |
| **Beta** | Everyday use | Asks you first | [Download](https://github.com/Praxis1337/Sauron/releases/download/channel-stable/sauron-linux-x86_64.tar.gz) · [Checksum](https://github.com/Praxis1337/Sauron/releases/tag/channel-stable) |
| **Dev** | Trying what's next | Installs by itself | [Download](https://github.com/Praxis1337/Sauron/releases/download/channel-dev/sauron-linux-x86_64.tar.gz) · [Checksum](https://github.com/Praxis1337/Sauron/releases/tag/channel-dev) |

You can change channel later in **Settings → General**.

### 2. Check it, unpack it, run it

Paste the SHA-256 from the release page in place of `<checksum>`:

```bash
echo "<checksum>  sauron-linux-x86_64.tar.gz" | sha256sum -c && \
  tar -xzf sauron-linux-x86_64.tar.gz && \
  ./sauron
```

That's all: no `sudo`, and nothing outside your own account. Put the `sauron` file somewhere you'll keep it before you run it, because updates replace it in place.

Sauron leaves the terminal by itself, so you can close it. Closing the window keeps Sauron running; to stop it, use **Settings → General → Turn off Sauron**.

### 3. Set up what you want

Nothing is encrypted, dimmed or shared until you ask for it:

- **Vault:** choose **Protect a browser or folder**. If `gocryptfs` is missing, Sauron can install it for your user.
- **Log time:** open the **Attendo** row to follow the days 1337 counts.
- **Monitor:** by default it only writes down what it finds. Pick **Normal** in **Settings → Protection** to get alerts on screen.

---

## Keyboard Shortcuts

| Shortcut | Where | What it does |
| :--- | :--- | :--- |
| **`Ctrl + P`** | Everywhere | Search pages, commands and notes |
| **`Ctrl + 1` – `Ctrl + 9`** | Everywhere | Go to a page |
| **`Alt + ←`** / **`Alt + →`** | Everywhere | Back and forward |
| **`Ctrl + /`** | Everywhere | Show the shortcuts |
| **`Esc`** | Everywhere | Close a popup or menu |
| **`Ctrl + N`** | Notes | New note |
| **`Ctrl + Shift + N`** | Notes | New folder |
| **`Ctrl + E`** | Notes | Switch between Edit and Read |
| **`F2`** | Notes | Rename the open note |

**On the island:**

| Do this | And |
| :--- | :--- |
| Click the time | The Today card opens: notifications, the month and your week |
| Rest the pointer on the hours | The week's total and your goal, in place of today's hours |
| Rest the pointer on the time, then press and slide | The screen dims less or more |
| Rest the pointer on the music | Back, pause and next come out |
| Right-click | The island's settings open |

---

## Useful Stuff to Know

- **X11 or Wayland:** The island and screen dimming need X11, which is what they were built for. On Wayland the rest of Sauron runs, and its popups are solid instead of glass.
- **Your files stay where they are:** A protected folder keeps its usual path. Locked, it looks empty; open, it works like any other folder.
- **Browsers lock themselves:** Open a protected browser from your app menu and Sauron asks to unlock it. Close it and it locks again. This works with Firefox, Zen, LibreWolf, Floorp, Waterfox, Chrome, Chromium, Brave, Edge, Opera and Vivaldi.
- **You don't type your password all day:** After you enter it, Sauron remembers it for 3 minutes, in memory only. Changing the password, removing encryption and other sensitive actions always ask again.
- **Phone unlock is the safe shortcut:** Only your phone can release the key. Face unlock keeps a copy of your vault password in the desktop keyring, so we recommend the phone.
- **Receiving is off until you turn it on:** Share has a fresh 6-digit code, and turns receiving off after 15 minutes without use.
- **Your notes are plain files:** Tasks live in `Tasks.md` and each note is a `.md` file, so an Obsidian vault can hold them.
- **You can't get stuck in the dark:** White keeps at least 55% of its brightness, and the dimming disappears if Sauron closes, even in GNOME's app list.
- **Less motion:** Turn animations off in GNOME's settings and Sauron stops sliding and fading too.

**Where your data lives:**

| What | Where |
| :--- | :--- |
| Settings | `~/.config/sauron/settings.ini` |
| Encrypted files | `~/.local/share/sauron/vault/` |
| Hours | `~/.local/share/sauron/logtime/` |
| Tasks and notes | `~/.local/share/sauron/focus/`, or `Sauron/` in your Obsidian vault |
| Audit log | `~/.local/share/sauron/audit.log` |
| Face unlock models | `~/.local/share/sauron-face/models/` |

---

## Complete Feature Breakdown

| Feature | What it does | Guide |
| :--- | :--- | :--- |
| **The island** | A pill over GNOME's clock with the time and your hours. It shows one thing at a time: a message, the Focus timer, music, a file on its way, an alert. You can answer alerts, eye breaks and Share offers right there. | [Island](docs/log-time.md#the-island) |
| **Log time** | Counts the time your session is in use and leaves out locked time. Shows today, the week and the month against your goal, and can follow the days 1337 Attendo counts. | [Log time](docs/log-time.md) |
| **Monitor** | Tells you about screenshots, screen sharing and recording, camera and microphone use, other accounts signing in, and remote connections (SSH, VNC, RDP). It only watches: it never stops or changes other programs. | [Privacy Watch](docs/privacy-watch.md) |
| **Vault** | Encrypts folders where they are with `gocryptfs`. Each folder or browser opens and locks on its own. | [Vault](docs/encrypted-vault.md) |
| **Protected browsers** | Encrypts a browser's whole profile: passwords, cookies, history and extensions. Caches stay outside, so it keeps its speed. | [Browsers](docs/browser-encryption.md) |
| **Ways to unlock** | Your password, your phone (QR code and Bluetooth), or your face on posts with an infrared camera. | [Unlock methods](docs/unlock-methods.md) |
| **Share** | Sends files, folders and text straight to another post, encrypted end to end. An interrupted transfer picks up where it stopped. | [Share](docs/share.md) |
| **Focus and Notes** | Flow, Sprint and Pomodoro timers, a task board, and linked Markdown notes with a graph. | [Focus and Notes](docs/focus-and-notes.md) |
| **Eyes** | Dims and tints the screen, and reminds you to look away for 20 seconds every 20, 30 or 40 minutes. It pauses while the screen is locked. | [Eyes](docs/eyes-comfort.md) |
| **Signed updates** | Every update is checked against an Ed25519 signature and a SHA-256 hash before it replaces anything. | [Updates](docs/updates-and-releases.md) |

---

## Tech Stack

| Layer | Library | Why |
| :--- | :--- | :--- |
| **Interface** | `iced 0.14` (`wgpu`, with `tiny-skia` as fallback) | A native window drawn on the GPU, or without one |
| **Island drawing** | `tiny-skia` + `cosmic-text` | Smooth shapes and text in its own X11 window |
| **X11** | `x11rb` | The island, screen dimming and screenshot detection |
| **D-Bus** | `zbus` | Notifications and capture requests |
| **Folder encryption** | `gocryptfs` (FUSE) | Proven encryption that runs without `sudo` |
| **Phone unlock** | `libwebauthn` | Passkeys over QR code and Bluetooth |
| **Face unlock** | `tract-onnx` | Runs the models with no native libraries |
| **Share** | `spake2` + `aes-gcm` | A short code becomes a strong key |
| **Updates** | `ed25519-dalek` + `sha2` | Signatures and checksums |

---

## Repository Structure

```text
Sauron/
├── README.md                # You are here
├── VAULT.md                 # How encrypted folders behave, and recovery
├── MAINTAINERS.md           # Release checklist
├── install-user.py          # Installs a local build for your user
├── assets/                  # Logo, icons, screenshots, pinned model lists
├── docs/                    # A guide for each feature
├── release/                 # Notes and banner for the next release
├── tests/                   # Integration tests and fixtures
└── src/
    ├── main.rs              # Entry point: the app, alerts, breaks, browser launcher
    ├── app/                 # The window: state, messages, pages
    │   └── desktop_clock/   # The island
    ├── net_watch/           # Remote connections
    ├── screenshots/         # Screenshots and recordings
    ├── devices/             # Camera and microphone
    ├── logtime/             # Time in use, and locks
    ├── vault/               # gocryptfs, backups, phone and face keys
    ├── browsers/            # Browser profiles and app-menu entries
    ├── face/                # Face recognition
    ├── share/               # Discovery, encryption and transfers
    ├── focus/               # Tasks.md and notes
    ├── eye_comfort/         # Dimming and the break timer
    ├── glass_card/          # The glass windows alerts and breaks use
    └── updates.rs           # Signed updates
```

---

## Command Line

```text
Usage: sauron [OPTIONS]

Options:
  --gui           Open Home (default)
  --settings      Open Settings
  --foreground    Stay attached to the terminal
  --version, -V   Print version information and exit
  --help, -h      Print this help information
```

Running `./sauron` a second time brings the open window forward.

---

## Build from Source

You need **Rust 1.90** or newer and a few system libraries. On Debian or Ubuntu:

```bash
sudo apt-get install -y build-essential pkg-config libdbus-1-dev libudev-dev
```

Then:

```bash
git clone https://github.com/Praxis1337/Sauron.git
cd Sauron
cargo build --release --locked
python3 install-user.py
```

`install-user.py` is optional. It copies the program to `~/.local/share/sauron-app/bin/sauron`, adds it to your app menu and starts it at login. A build you make yourself never updates itself.

The Vault also needs `rsync`, `/dev/fuse` and `fusermount3` (or `fusermount`), which most desktops already have.

Before you open a pull request:

```bash
cargo fmt --check
cargo clippy --locked --all-targets
cargo test -j 2
```

---

## Troubleshooting & Uninstall

- **The island isn't there:** Turn on **Settings → Island → Show the island**. It needs an X11 session, and hides on the lock screen and under full-screen apps.
- **Monitor found something but no alert appeared:** The default level, **Relaxed**, only writes it down. Choose **Normal** in **Settings → Protection**.
- **The Vault says something is missing:** Install `gocryptfs` from **Settings → Encryption**.
- **A folder won't lock:** A program still has files open in it. Sauron names it, and **Close them and lock** takes care of it.
- **A post doesn't show in Share:** Its Share page must be open, or its Receive on. For another cluster, type the post's name, such as `c1r4p7`.
- **Something else:** Run `./sauron --foreground` to see its messages, or open **Settings → General → Help → Bug report**. Read the report before you share it.

**To uninstall:**

1. **Get your files back first.** Open **Settings → Encryption → Stop encrypting** and choose **All of them**. Your encrypted files live in `~/.local/share/sauron`: delete that folder too early and they are gone.
2. Choose **Settings → General → Turn off Sauron**.
3. Delete the `sauron` file you downloaded, then its menu entry, login entry and icon:

   ```bash
   rm -rf ~/.local/share/sauron-app ~/.local/share/applications/sauron.desktop ~/.config/autostart/sauron.desktop ~/.local/share/icons/hicolor/512x512/apps/sauron.png
   ```

---

## Documentation

| Guide | What's in it |
| :--- | :--- |
| [How Sauron works](docs/how-it-works.md) | Three maps, and the hard parts |
| [Architecture](docs/architecture.md) | How the app is put together |
| [Log time and the island](docs/log-time.md) | Hours, locks, Attendo and the top bar |
| [Privacy Watch](docs/privacy-watch.md) | What Monitor sees, and how |
| [Encrypted Vault](docs/encrypted-vault.md) · [VAULT.md](VAULT.md) | Encryption, backups and recovery |
| [Browser encryption](docs/browser-encryption.md) | Profiles, launchers and automatic locking |
| [Unlock methods](docs/unlock-methods.md) | Phone and face |
| [Share](docs/share.md) | Finding posts, and the transfer protocol |
| [Focus and Notes](docs/focus-and-notes.md) | The files and how they're saved |
| [Eyes Comfort](docs/eyes-comfort.md) | Dimming, tints and breaks |
| [Logging and auditing](docs/logging-and-auditing.md) | The audit log and bug reports |
| [Updates and releases](docs/updates-and-releases.md) | Signing, channels and publishing |
| [Maintainers](MAINTAINERS.md) | The release checklist |

---

## Contributing & Credits

- **Found a bug?** Tell us on the [PRAXIS Club Discord](https://discord.gg/jwWfYKFNkX): your version, the steps, and what happened.
- **Have an idea?** Bring it to the same place. What students need on their posts decides what comes next.
- **Want to write code?** Pull requests are welcome: features, fixes, tests and docs.

Thanks to **SolarianStar** and everyone who has contributed. Face unlock uses two recognition models by [InsightFace](https://github.com/deepinsight/insightface) (SCRFD and ArcFace), which InsightFace shares for non-commercial use. Interface icons are from [Tabler Icons](assets/icons/LICENSE). The wallpaper in the island animation is "Mirror" by Uday Nakade, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), with its colours and light changed.

---

<div align="center">

<img src="assets/sauron.png" width="56" alt="" />

**Built by the PRAXIS community, for everyone who shares a post at 1337 Rabat.**

MIT License · [github.com/Praxis1337/Sauron](https://github.com/Praxis1337/Sauron) · [Discord](https://discord.gg/jwWfYKFNkX)

</div>
